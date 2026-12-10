use nix::poll::{PollFd, PollFlags, poll};
use signal_hook::{consts::SIGTERM, flag};
use socket2::{Domain, Protocol, SockAddr, Socket, Type};
use std::{
    collections::{HashMap, VecDeque},
    env, io,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket},
    os::fd::AsFd,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const GROUP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
const MDNS: u16 = 5353;
const PEER: u16 = 53531;
const MAX_DNS: usize = 9000;
const LIMIT: usize = 256;
const WINDOW: Duration = Duration::from_secs(3);
const MULTICAST: u8 = 0;
const LEGACY_QUERY: u8 = 1;
const LEGACY_REPLY: u8 = 2;

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "usage: mdnsforwarder LOCAL_IPV4 PEER_IPV4 (distinct /24 LANs)",
    )
}

fn addresses(args: Vec<String>) -> io::Result<(Ipv4Addr, Ipv4Addr)> {
    let [local, peer]: [String; 2] = args.try_into().map_err(|_| invalid())?;
    let parse = |s: String| s.parse::<Ipv4Addr>().map_err(|_| invalid());
    let (local, peer) = (parse(local)?, parse(peer)?);
    if local.octets()[..3] == peer.octets()[..3] {
        return Err(invalid());
    }
    Ok((local, peer))
}

fn endpoint(ip: Ipv4Addr, port: u16) -> SocketAddr {
    SocketAddrV4::new(ip, port).into()
}

fn lan_socket(local: Ipv4Addr, group: SocketAddr, legacy: bool) -> io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    socket.set_multicast_if_v4(&local)?;
    socket.set_multicast_ttl_v4(255)?;
    socket.set_multicast_loop_v4(true)?;
    if legacy {
        socket.bind(&SockAddr::from(endpoint(local, 0)))?;
    } else {
        #[cfg(target_os = "linux")]
        socket.set_multicast_all_v4(false)?;
        socket.bind(&SockAddr::from(group))?;
        socket.join_multicast_v4(&GROUP, &local)?;
    }
    Ok(socket.into())
}

// Skip wire-format labels without following compression pointers. Only question
// class fields are edited; offsets and compressed names remain valid.
fn multicast_questions(packet: &mut [u8]) -> Option<()> {
    if packet[2] & 0x80 != 0 {
        return Some(());
    }
    let mut pos = 12;
    for _ in 0..u16::from_be_bytes([packet[4], packet[5]]) {
        loop {
            let label = *packet.get(pos)?;
            pos += 1;
            match label {
                0 => break,
                1..=63 => pos += usize::from(label),
                192..=255 => {
                    packet.get(pos)?;
                    pos += 1;
                    break;
                }
                _ => return None,
            }
        }
        packet.get(pos + 3)?;
        packet[pos + 2] &= 0x7f;
        pos += 4;
    }
    Some(())
}

fn valid(packet: &[u8]) -> bool {
    (12..=MAX_DNS).contains(&packet.len()) && packet[2] & 0x78 == 0
}

struct Client {
    address: SocketAddr,
    id: [u8; 2],
    expires: Instant,
}
struct Pending {
    socket: UdpSocket,
    port: u16,
    id: [u8; 2],
    expires: Instant,
}

struct Relay {
    local: Ipv4Addr,
    group: SocketAddr,
    lan: UdpSocket,
    peer: UdpSocket,
    // Suppress only our own re-injected packets. Local Avahi and Homebridge
    // also originate genuine mDNS records from this same host and port.
    echoes: VecDeque<(Instant, Vec<u8>)>,
    clients: HashMap<u32, Client>,
    pending: HashMap<u32, Pending>,
    sequence: u32,
}

impl Relay {
    fn open(local: Ipv4Addr, remote: Ipv4Addr, port: u16) -> io::Result<Self> {
        let group = endpoint(GROUP, port);
        let lan = lan_socket(local, group, false)?;
        let peer = UdpSocket::bind(endpoint(local, PEER))?;
        peer.connect(endpoint(remote, PEER))?;
        Ok(Self {
            local,
            group,
            lan,
            peer,
            echoes: VecDeque::new(),
            clients: HashMap::new(),
            pending: HashMap::new(),
            sequence: 0,
        })
    }

    fn on_lan(&self, source: SocketAddr) -> bool {
        let SocketAddr::V4(v4) = source else {
            return false;
        };
        let bytes = v4.ip().octets();
        bytes[..3] == self.local.octets()[..3] && !matches!(bytes[3], 0 | 255)
    }

    fn send_peer(&self, kind: u8, token: u32, data: &[u8]) -> io::Result<()> {
        let mut frame = Vec::with_capacity(5 + data.len());
        frame.push(kind);
        frame.extend_from_slice(&token.to_be_bytes());
        frame.extend_from_slice(data);
        self.peer.send(&frame).map(|_| ())
    }

    fn local_packet(&mut self, src: SocketAddr, data: &mut [u8], now: Instant) -> io::Result<()> {
        if !self.on_lan(src) || !valid(data) {
            return Ok(());
        }
        if src.port() == self.group.port() {
            if src.ip() == self.local
                && let Some(i) = self.echoes.iter().position(|(_, p)| p == data)
            {
                self.echoes.remove(i);
                return Ok(());
            }
            if multicast_questions(data).is_some() {
                self.send_peer(MULTICAST, 0, data)?;
            }
        } else if data[2] & 0x80 == 0 && self.clients.len() < LIMIT {
            if src.ip() == self.local && self.pending.values().any(|p| p.port == src.port()) {
                return Ok(());
            }
            self.sequence = self.sequence.wrapping_add(1);
            let token = self.sequence;
            self.clients.insert(
                token,
                Client {
                    address: src,
                    id: [data[0], data[1]],
                    expires: now + WINDOW,
                },
            );
            self.send_peer(LEGACY_QUERY, token, data)?;
        }
        Ok(())
    }

    fn peer_packet(&mut self, frame: &[u8], now: Instant) -> io::Result<()> {
        let Some((header, data)) = frame.split_at_checked(5) else {
            return Ok(());
        };
        if !valid(data) {
            return Ok(());
        }
        let token = u32::from_be_bytes(header[1..5].try_into().unwrap());
        match header[0] {
            MULTICAST => {
                if self.echoes.len() >= LIMIT {
                    return Ok(());
                }
                self.lan.send_to(data, self.group)?;
                self.echoes.push_back((now + WINDOW, data.to_vec()));
            }
            LEGACY_QUERY
                if data[2] & 0x80 == 0
                    && self.pending.len() < LIMIT
                    && !self.pending.contains_key(&token) =>
            {
                let socket = lan_socket(self.local, self.group, true)?;
                let port = socket.local_addr()?.port();
                socket.send_to(data, self.group)?;
                self.pending.insert(
                    token,
                    Pending {
                        socket,
                        port,
                        id: [data[0], data[1]],
                        expires: now + WINDOW,
                    },
                );
            }
            LEGACY_REPLY if data[2] & 0x80 != 0 => {
                if let Some(c) = self.clients.get(&token)
                    && data[..2] == c.id
                {
                    self.lan.send_to(data, c.address)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn expire(&mut self, now: Instant) {
        self.clients.retain(|_, c| c.expires > now);
        self.pending.retain(|_, p| p.expires > now);
        while self
            .echoes
            .front()
            .is_some_and(|(expiry, _)| *expiry <= now)
        {
            self.echoes.pop_front();
        }
    }

    fn step(&mut self, timeout_ms: u16) -> io::Result<()> {
        self.expire(Instant::now());
        let tokens: Vec<_> = self.pending.keys().copied().collect();
        let mut fds: Vec<_> = [&self.lan, &self.peer]
            .into_iter()
            .chain(tokens.iter().map(|t| &self.pending[t].socket))
            .map(|s| PollFd::new(s.as_fd(), PollFlags::POLLIN))
            .collect();
        poll(&mut fds[..], timeout_ms)?;
        let ready: Vec<_> = fds
            .iter()
            .enumerate()
            .filter(|(_, fd)| !fd.revents().unwrap_or(PollFlags::POLLERR).is_empty())
            .map(|(i, _)| i)
            .collect();
        drop(fds);
        let now = Instant::now();
        let mut buf = [0; MAX_DNS + 6]; // One byte beyond largest valid peer frame detects oversize datagrams.
        for i in ready {
            match i {
                0 => {
                    let (n, src) = self.lan.recv_from(&mut buf)?;
                    self.local_packet(src, &mut buf[..n], now)?;
                }
                1 => {
                    let n = self.peer.recv(&mut buf)?;
                    self.peer_packet(&buf[..n], now)?;
                }
                _ => {
                    let token = tokens[i - 2];
                    let p = &self.pending[&token];
                    let (n, src) = p.socket.recv_from(&mut buf)?;
                    if self.on_lan(src)
                        && src.port() == self.group.port()
                        && valid(&buf[..n])
                        && buf[2] & 0x80 != 0
                        && buf[..2] == p.id
                    {
                        self.send_peer(LEGACY_REPLY, token, &buf[..n])?;
                    }
                }
            }
        }
        Ok(())
    }

    fn serve(&mut self, stop: &AtomicBool) -> io::Result<()> {
        while !stop.load(Ordering::Relaxed) {
            if let Err(error) = self.step(500) {
                match error.kind() {
                    io::ErrorKind::Interrupted | io::ErrorKind::ConnectionRefused => (),
                    _ => return Err(error),
                }
            }
        }
        Ok(())
    }
}

fn start(args: Vec<String>, stop: Arc<AtomicBool>) -> io::Result<()> {
    let (local, peer) = addresses(args)?;
    flag::register(SIGTERM, stop.clone())?;
    Relay::open(local, peer, MDNS)?.serve(&stop)
}

fn main() -> io::Result<()> {
    start(
        env::args().skip(1).collect(),
        Arc::new(AtomicBool::new(false)),
    )
}

#[cfg(test)]
mod tests;
