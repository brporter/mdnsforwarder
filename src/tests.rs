use super::*;

fn ip(s: &str) -> Ipv4Addr {
    s.parse().unwrap()
}
fn query() -> Vec<u8> {
    let mut data = vec![0x12, 0x34, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    data.extend_from_slice(b"\x04test\x05local\0\0\x01\x80\x01");
    data
}
fn frame(kind: u8, token: u32, data: &[u8]) -> Vec<u8> {
    [&[kind][..], &token.to_be_bytes(), data].concat()
}
fn receive(sock: &UdpSocket) -> Vec<u8> {
    sock.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    let mut buf = [0; 1024];
    let n = sock.recv(&mut buf).unwrap();
    buf[..n].to_vec()
}

#[test]
fn configuration_and_service_lifecycle() {
    assert!(main().is_err());
    assert!(addresses(["bad", "10.0.0.1"].map(String::from).to_vec()).is_err());
    assert!(addresses(["127.0.0.1", "127.0.0.2"].map(String::from).to_vec()).is_err());
    let args = ["127.0.0.1", "127.0.1.2"].map(String::from);
    let stop = Arc::new(AtomicBool::new(false));
    let running = stop.clone();
    let worker = std::thread::spawn(move || start(args.to_vec(), running));
    std::thread::sleep(Duration::from_millis(50));
    stop.store(true, Ordering::Relaxed);
    worker.join().unwrap().unwrap();
}

#[test]
fn question_flags_and_packet_limits() {
    let mut data = query();
    data[5] = 2;
    data.extend_from_slice(&[0xc0, 12, 0, 28, 0x80, 1]);
    assert!(multicast_questions(&mut data).is_some());
    assert_eq!(data[data.len() - 2], 0);
    assert_eq!(data[24], 0);
    for suffix in [&[0x40][..], &[0xc0], &[63], &[0, 0, 1]] {
        let mut broken = query();
        broken.truncate(12);
        broken.extend_from_slice(suffix);
        assert!(multicast_questions(&mut broken).is_none());
    }
    assert!(!valid(&[0; 11]));
    assert!(!valid(&[0; MAX_DNS + 1]));
    data[2] = 0x08;
    assert!(!valid(&data));
    data[2] = 0x84;
    let original = data.clone();
    assert!(multicast_questions(&mut data).is_some());
    assert_eq!(data, original);
}

#[test]
fn relay_routes_queries_responses_and_suppresses_its_own_copies() {
    let now = Instant::now();
    let local = ip("127.0.0.1");
    let remote = ip("127.1.0.1");
    let port = 15453;
    let mut r = Relay::open(local, remote, port).unwrap();
    let peer = UdpSocket::bind(endpoint(remote, PEER)).unwrap();
    peer.connect(endpoint(local, PEER)).unwrap();
    assert!(!r.on_lan("[::1]:5353".parse().unwrap()));
    let src = endpoint(local, port);
    let mut q = query();
    r.local_packet(endpoint(remote, port), &mut q, now).unwrap();
    r.local_packet(src, &mut q, now).unwrap();
    assert_eq!(receive(&peer), frame(MULTICAST, 0, &q));
    peer.send(&frame(MULTICAST, 0, &q)).unwrap();
    r.step(500).unwrap();
    assert_eq!(r.echoes.len(), 1);
    r.step(500).unwrap();
    assert!(r.echoes.is_empty());

    // A genuine answer from another local process must still pass.
    let mut answer = q.clone();
    answer[2] = 0x84;
    r.local_packet(src, &mut answer, now).unwrap();
    assert_eq!(receive(&peer), frame(MULTICAST, 0, &answer));
    r.peer_packet(&[0; 2], now).unwrap();
    r.peer_packet(&[0; 10], now).unwrap();
    r.peer_packet(&frame(99, 1, &answer), now).unwrap();

    // One-shot DNS keeps the requesting client's address, port and DNS ID.
    let client = UdpSocket::bind(endpoint(local, 0)).unwrap();
    let client_addr = client.local_addr().unwrap();
    r.local_packet(client_addr, &mut q, now).unwrap();
    assert_eq!(receive(&peer), frame(LEGACY_QUERY, 1, &q));
    r.peer_packet(&frame(LEGACY_QUERY, 40, &q), now).unwrap();
    let ephemeral = r.pending[&40].socket.local_addr().unwrap();
    r.step(500).unwrap(); // our own one-shot query was multicast locally
    assert_eq!(r.clients.len(), 1);
    let responder = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).unwrap();
    responder.set_reuse_address(true).unwrap();
    responder.bind(&endpoint(local, port).into()).unwrap();
    responder.send_to(&answer, &ephemeral.into()).unwrap();
    r.step(500).unwrap();
    assert_eq!(receive(&peer), frame(LEGACY_REPLY, 40, &answer));
    r.peer_packet(&frame(LEGACY_REPLY, 1, &answer), now)
        .unwrap();
    assert_eq!(receive(&client), answer);

    let mut malformed = q.clone();
    malformed[12] = 128;
    r.local_packet(src, &mut malformed, now).unwrap();
    r.local_packet(client_addr, &mut answer.clone(), now)
        .unwrap();
    responder.send_to(&q, &ephemeral.into()).unwrap();
    r.step(500).unwrap();
    let mut wrong = answer.clone();
    wrong[1] ^= 1;
    r.peer_packet(&frame(LEGACY_REPLY, 1, &wrong), now).unwrap();
    r.peer_packet(&frame(LEGACY_REPLY, 9, &answer), now)
        .unwrap();
    r.peer_packet(&frame(LEGACY_QUERY, 40, &q), now).unwrap();
    assert_eq!(r.pending.len(), 1);
    for _ in 0..LIMIT {
        r.echoes.push_back((now + WINDOW, q.clone()));
    }
    r.peer_packet(&frame(MULTICAST, 0, &q), now).unwrap();
    assert_eq!(r.echoes.len(), LIMIT);
    r.expire(now + WINDOW);
    assert!(r.echoes.is_empty() && r.clients.is_empty() && r.pending.is_empty());
}

#[test]
fn recovers_when_peer_is_down() {
    let local = ip("127.0.2.1");
    let mut r = Relay::open(local, ip("127.0.3.1"), 15553).unwrap();
    r.send_peer(MULTICAST, 0, &query()).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let running = stop.clone();
    let worker = std::thread::spawn(move || r.serve(&running));
    std::thread::sleep(Duration::from_millis(100));
    stop.store(true, Ordering::Relaxed);
    worker.join().unwrap().unwrap();
}

#[cfg(target_os = "linux")]
mod failures {
    use super::*;

    // Linux seccomp can return an errno from a selected call in just the
    // calling thread. Exercise the real socket paths without mocking the relay.
    fn deny(syscall: libc::c_long, option: Option<i32>, action: impl FnOnce() + Send) {
        std::thread::scope(|scope| {
            scope
                .spawn(move || {
                    const LOAD: u16 = 0x20;
                    const EQUAL: u16 = 0x15;
                    const RETURN: u16 = 0x06;
                    let ins = |code, jf, k| libc::sock_filter { code, jt: 0, jf, k };
                    let mut filter = vec![
                        ins(LOAD, 0, 0),
                        ins(EQUAL, if option.is_some() { 3 } else { 1 }, syscall as u32),
                    ];
                    if let Some(opt) = option {
                        // seccomp_data.args[2] contains the setsockopt option number.
                        filter.extend([ins(LOAD, 0, 32), ins(EQUAL, 1, opt as u32)]);
                    }
                    filter.extend([
                        ins(RETURN, 0, libc::SECCOMP_RET_ERRNO | libc::EPERM as u32),
                        ins(RETURN, 0, libc::SECCOMP_RET_ALLOW),
                    ]);
                    let program = libc::sock_fprog {
                        len: filter.len() as _,
                        filter: filter.as_mut_ptr(),
                    };
                    // program and its instructions are live until the kernel copies them.
                    unsafe {
                        assert_eq!(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0), 0);
                        assert_eq!(
                            libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &program),
                            0
                        );
                    }
                    action();
                })
                .join()
                .unwrap()
        });
    }

    #[test]
    fn socket_setup_and_configuration_failures() {
        let local = ip("127.2.1.1");
        let group = endpoint(GROUP, 16553);
        let remote = ip("127.2.2.1");
        for opt in [
            libc::SO_REUSEADDR,
            libc::IP_MULTICAST_IF,
            libc::IP_MULTICAST_TTL,
            libc::IP_MULTICAST_LOOP,
            libc::IP_MULTICAST_ALL,
            libc::IP_ADD_MEMBERSHIP,
        ] {
            deny(libc::SYS_setsockopt, Some(opt), || {
                assert!(lan_socket(local, group, false).is_err())
            });
        }
        deny(libc::SYS_bind, None, || {
            assert!(lan_socket(local, group, true).is_err());
            assert!(lan_socket(local, group, false).is_err());
        });
        deny(libc::SYS_socket, None, || {
            assert!(Relay::open(local, remote, 16553).is_err())
        });
        deny(libc::SYS_connect, None, || {
            assert!(Relay::open(local, remote, 16553).is_err())
        });
        let _occupied = UdpSocket::bind(endpoint(local, PEER)).unwrap();
        assert!(
            start(
                vec![local.to_string(), remote.to_string()],
                Arc::new(AtomicBool::new(true))
            )
            .is_err()
        );
        assert!(addresses(vec![local.to_string(), "bad".into()]).is_err());
    }

    #[test]
    fn signal_install_failure_in_fresh_process() {
        const KEY: &str = "MDNS_TEST_SIGNAL_FAILURE";
        if std::env::var_os(KEY).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "tests::failures::signal_install_failure_in_fresh_process",
                ])
                .env(KEY, "1")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        deny(libc::SYS_rt_sigaction, None, || {
            assert!(
                start(
                    vec!["127.3.1.1".into(), "127.3.2.1".into()],
                    Arc::new(AtomicBool::new(true))
                )
                .is_err()
            );
        });
    }

    #[test]
    fn receive_transmit_and_poll_failures() {
        let local = ip("127.3.0.1");
        let remote = ip("127.4.0.1");
        let port = 17553;
        let mut r = Relay::open(local, remote, port).unwrap();
        let peer = UdpSocket::bind(endpoint(remote, PEER)).unwrap();
        peer.connect(endpoint(local, PEER)).unwrap();
        let now = Instant::now();
        let q = query();
        let mut answer = q.clone();
        answer[2] = 0x84;
        let direct = endpoint(local, 9876);
        let src = endpoint(local, port);
        deny(libc::SYS_ppoll, None, || {
            assert!(r.serve(&AtomicBool::new(false)).is_err())
        });
        deny(libc::SYS_sendto, None, || {
            assert!(r.local_packet(src, &mut q.clone(), now).is_err());
            assert!(r.local_packet(direct, &mut q.clone(), now).is_err());
            assert!(r.peer_packet(&frame(MULTICAST, 0, &q), now).is_err());
            assert!(r.peer_packet(&frame(LEGACY_QUERY, 15, &q), now).is_err());
            assert!(
                r.peer_packet(&frame(LEGACY_REPLY, 1, &answer), now)
                    .is_err()
            );
        });
        for call in [libc::SYS_socket, libc::SYS_getsockname] {
            deny(call, None, || {
                assert!(r.peer_packet(&frame(LEGACY_QUERY, 15, &q), now).is_err())
            });
        }

        peer.send(&frame(MULTICAST, 0, &q)).unwrap();
        deny(libc::SYS_sendto, None, || assert!(r.step(500).is_err()));
        r.lan.send_to(&q, r.group).unwrap();
        deny(libc::SYS_recvfrom, None, || assert!(r.step(500).is_err()));
        deny(libc::SYS_sendto, None, || assert!(r.step(500).is_err()));

        r.peer_packet(&frame(LEGACY_QUERY, 45, &q), now).unwrap();
        r.step(500).unwrap();
        let p = r.pending[&45].socket.local_addr().unwrap();
        let sender = UdpSocket::bind(src).unwrap();
        sender.send_to(&answer, p).unwrap();
        deny(libc::SYS_recvfrom, None, || assert!(r.step(500).is_err()));
        deny(libc::SYS_sendto, None, || assert!(r.step(500).is_err()));
    }
}

fn test_pair(port: u16) -> (Relay, UdpSocket) {
    let local = ip("127.5.0.1");
    let remote = ip("127.5.1.1");
    let relay = Relay::open(local, remote, port).unwrap();
    let peer = UdpSocket::bind(endpoint(remote, PEER)).unwrap();
    peer.connect(endpoint(local, PEER)).unwrap();
    (relay, peer)
}

fn assert_quiet(socket: &UdpSocket) {
    socket.set_nonblocking(true).unwrap();
    let error = socket.recv(&mut [0; 1]).unwrap_err();
    socket.set_nonblocking(false).unwrap();
    assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
}

fn address_answer(host: u8, ttl: u32) -> Vec<u8> {
    let mut data = b"\x12\x34\x84\0\0\0\0\x01\0\0\0\0\x04test\x05local\0\0\x01\0\x01".to_vec();
    data.extend(ttl.to_be_bytes());
    data.extend([0, 4, 192, 168, 1, host]);
    data
}

#[test]
fn goodbye_and_identical_copies() {
    let (mut relay, peer) = test_pair(18553);
    let now = Instant::now();
    let local = endpoint(relay.local, relay.group.port());
    let mut goodbye = address_answer(5, 0);
    let expected = frame(MULTICAST, 0, &goodbye);

    relay.peer_packet(&expected, now).unwrap();
    relay
        .local_packet(endpoint(ip("127.5.0.2"), local.port()), &mut goodbye, now)
        .unwrap();
    assert_eq!(receive(&peer), expected);

    // Consume one echo. A subsequent identical local publication must pass.
    relay.local_packet(local, &mut goodbye, now).unwrap();
    assert_quiet(&peer);
    relay.local_packet(local, &mut goodbye, now).unwrap();
    assert_eq!(receive(&peer), expected);
}

#[test]
fn concurrent_legacy_replies() {
    let (mut relay, peer) = test_pair(19553);
    let now = Instant::now();
    let clients = [1, 2].map(|token| {
        let socket = UdpSocket::bind(endpoint(relay.local, 0)).unwrap();
        relay
            .local_packet(socket.local_addr().unwrap(), &mut query(), now)
            .unwrap();
        assert_eq!(receive(&peer), frame(LEGACY_QUERY, token, &query()));
        socket
    });

    // Both clients used the same DNS ID. Only the token distinguishes them.
    for (token, host) in [(2, 6), (1, 7), (2, 8)] {
        let answer = address_answer(host, 10);
        relay
            .peer_packet(&frame(LEGACY_REPLY, token, &answer), now)
            .unwrap();
        assert_eq!(receive(&clients[token as usize - 1]), answer);
    }

    relay.expire(now + WINDOW);
    relay
        .peer_packet(
            &frame(LEGACY_REPLY, 1, &address_answer(9, 10)),
            now + WINDOW,
        )
        .unwrap();
    for client in clients {
        assert_quiet(&client);
    }
}

#[test]
fn legacy_limits_and_reuse() {
    let (mut relay, peer) = test_pair(20553);
    let now = Instant::now();
    let client = endpoint(ip("127.5.0.2"), 50000);
    for token in 1..=LIMIT as u32 {
        relay.local_packet(client, &mut query(), now).unwrap();
        assert_eq!(receive(&peer), frame(LEGACY_QUERY, token, &query()));
        relay
            .peer_packet(&frame(LEGACY_QUERY, token, &query()), now)
            .unwrap();
    }

    let extra = frame(LEGACY_QUERY, LIMIT as u32 + 1, &query());
    relay.local_packet(client, &mut query(), now).unwrap();
    relay.peer_packet(&extra, now).unwrap();
    assert_quiet(&peer);
    assert_eq!(relay.clients.len(), LIMIT);
    assert_eq!(relay.pending.len(), LIMIT);
    assert!(relay.pending.contains_key(&1));

    let later = now + WINDOW;
    relay.expire(later);
    relay.local_packet(client, &mut query(), later).unwrap();
    assert_eq!(receive(&peer), extra);
    relay.peer_packet(&extra, later).unwrap();
    assert_eq!(relay.pending.len(), 1);
}
