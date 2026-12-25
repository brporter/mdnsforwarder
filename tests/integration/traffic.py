"""Send one-shot DNS queries from independent client sockets."""
import socket
import sys
import time

GROUP = ("224.0.0.251", 5353)
# Two clients reuse a DNS ID but ask about different services.
HEADER = bytes.fromhex("1234 0000 0001 0000 0000 0000")
PTR = b"\x04_tcp\x05local\0\0\x0c\0\x01"


def question(service):
    return HEADER + bytes([len(service)]) + service + PTR


def legacy():
    clients = {}
    for service, names in [(b"_demo", {b"First", b"Second"}), (b"_other", {b"Third"})]:
        client = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        client.sendto(question(service), GROUP)
        clients[client] = names

    deadline = time.monotonic() + 3
    for client, expected in clients.items():
        found = set()
        while found != expected:
            client.settimeout(max(0, deadline - time.monotonic()))
            data, source = client.recvfrom(9000)
            assert source == ("10.88.1.3", GROUP[1]), source
            assert data[:2] == HEADER[:2] and data[2] & 128, data
            names = {n for n in (b"First", b"Second", b"Third") if n in data}
            assert names and names <= expected, data
            found.update(names)


def identical(mode):
    packet = question(b"_copies")
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        if mode == "send":
            sock.bind(("", GROUP[1]))
            sock.sendto(packet, GROUP)
            return

        sock.bind(GROUP)
        membership = socket.inet_aton(GROUP[0]) + socket.inet_aton("0.0.0.0")
        sock.setsockopt(socket.IPPROTO_IP, socket.IP_ADD_MEMBERSHIP, membership)
        print("Listening", flush=True)
        deadline = time.monotonic() + 4
        count = 0
        while time.monotonic() < deadline:
            sock.settimeout(0.25)
            try:
                data, source = sock.recvfrom(9000)
            except socket.timeout:
                continue
            if data == packet:
                assert source == ("10.88.1.3", GROUP[1]), source
                count += 1
        assert count == 2, count


def load(seconds):
    client = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    packet = question(b"_absent")
    end = time.monotonic() + seconds
    count = 0
    while time.monotonic() < end:
        client.sendto(packet, GROUP)
        count += 1
        time.sleep(0.002)
    print(f"Sent {count} queries in {seconds}s")
    assert count > 1000


if sys.argv[1] == "legacy":
    legacy()
elif sys.argv[1] in ("send", "listen"):
    identical(sys.argv[1])
else:
    load(int(sys.argv[1]))
