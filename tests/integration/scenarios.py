"""Exercise production relays on two routed, multicast-isolated LANs."""
import os
import subprocess
import time

WEST = "west-relay"
EAST = "east-relay"
PORT = "8080"
SERVICE = "_demo._tcp"


def run(host, *args, background=False, timeout=20):
    cmd = ["docker", "compose", "exec", "-T"]
    if background:
        cmd.append("-d")
    return subprocess.check_output(cmd + [host, *args], text=True, timeout=timeout).strip()


def setup():
    for host, site in [("client", 1), (WEST, 1), ("server", 2), (EAST, 2)]:
        run(host, "ip", "route", "add", f"10.88.{3-site}.0/24", "via", f"10.88.{site}.2")
        run(host, "sh", "-ec", """
            mkdir -p /run/dbus
            dbus-daemon --system
            avahi-daemon --daemonize --no-chroot
        """)
    run("server", "sh", "-ec", "echo reachable > index.html; exec python -m http.server 8080",
        background=True)


def start(host):
    local, remote = (1, 2) if host == WEST else (2, 1)
    run(host, "mdnsforwarder", f"10.88.{local}.3", f"10.88.{remote}.3", background=True)
    run(host, "sh", "-ec", "until ss -uan | grep -q ':53531 '; do sleep .1; done")


def publish(host, name, version="1", service=SERVICE):
    run(host, "avahi-publish-service", name, service, PORT, f"version={version}",
        background=True)


def browse(host, service=SERVICE):
    output = run(host, "avahi-browse", "-rtpk", service)
    return [line.split(";") for line in output.splitlines() if ";IPv4;" in line]


def discover(host, name, target, address, version="1", service=SERVICE):
    for _ in range(4):
        rows = browse(host, service)
        for row in rows:
            if row[0] == "=" and row[3:9] == [name, service, "local", target + ".local", address, PORT]:
                assert f'"version={version}"' in row[9], row
                return row[7], row[8]
    raise AssertionError((name, rows))


def absent(name):
    rows = browse("client")
    assert all(row[3] != name for row in rows), rows


def http(address, port):
    result = run("client", "python", "-c",
                 f"import urllib.request; print(urllib.request.urlopen('http://{address}:{port}/', timeout=3).read().decode())")
    assert result == "reachable", result


def discovery():
    print("Local publication, routed HTTP and isolation with zero or one relay")
    publish("server", "First")
    discover(EAST, "First", "server", "10.88.2.4")
    http("10.88.2.4", PORT)
    absent("First")
    start(WEST)
    absent("First")
    run(WEST, "pkill", "-x", "mdnsforwarder")
    start(EAST)
    absent("First")

    print("Bidirectional discovery, direct connection and relay-local publication")
    start(WEST)
    http(*discover("client", "First", "server", "10.88.2.4"))
    publish("client", "Reverse", service="_west._tcp")
    discover("server", "Reverse", "client", "10.88.1.4", service="_west._tcp")
    publish(EAST, "Second")
    publish("server", "Third", service="_other._tcp")
    discover("client", "Second", EAST, "10.88.2.3")
    discover("client", "Third", "server", "10.88.2.4", service="_other._tcp")
    print("Concurrent clients and multiple legacy responders")
    run("client", "python", "/traffic.py", "legacy")

    print("Goodbye and updated TXT record")
    run(EAST, "pkill", "-f", "^avahi-publish-service Second ")
    time.sleep(2)
    absent("Second")
    publish(EAST, "Second", "2")
    discover("client", "Second", EAST, "10.88.2.3", "2")


def identical_publishers():
    print("Two processes on the relay host send identical multicast queries")
    run("client", "sh", "-ec", "python /traffic.py listen > /tmp/copies 2>&1 && touch /tmp/pass",
        background=True)
    run("client", "sh", "-ec", "until grep -qs Listening /tmp/copies; do sleep .1; done")
    for _ in range(2):
        run(EAST, "python", "/traffic.py", "send")
    run("client", "sh", "-ec", "sleep 4; cat /tmp/copies; test -f /tmp/pass")


def disruption():
    print("Peer restart and recovery")
    run(EAST, "pkill", "-x", "mdnsforwarder")
    publish("server", "Offline")
    absent("Offline")
    start(EAST)
    discover("client", "Offline", "server", "10.88.2.4")

    print("Block peer traffic while routed HTTP still works")
    rule = ["FORWARD", "-p", "udp", "--dport", "53531", "-j", "DROP"]
    run("router", "iptables", "-I", *rule)
    publish("server", "Blocked")
    http("10.88.2.4", PORT)
    absent("Blocked")
    run("router", "iptables", "-D", *rule)
    discover("client", "Blocked", "server", "10.88.2.4")

    print("Delay, loss, duplication and reordering")
    for device in ("eth0", "eth1"):
        run("router", "tc", "qdisc", "add", "dev", device, "root", "netem",
            "delay", "80ms", "loss", "2%", "duplicate", "10%", "reorder", "25%")
    publish("server", "Impaired")
    discover("client", "Impaired", "server", "10.88.2.4")
    for device in ("eth0", "eth1"):
        run("router", "tc", "qdisc", "del", "dev", device, "root")


def resources(host):
    data = run(host, "sh", "-ec", """
        pid=$(pgrep -x mdnsforwarder)
        echo "$pid"
        ls /proc/$pid/fd | wc -l
        awk '/VmRSS/ {print $2}' /proc/$pid/status
    """)
    return tuple(map(int, data.split()))


def endurance():
    print("Sustained traffic and resource recovery")
    time.sleep(4)
    before = {host: resources(host) for host in (WEST, EAST)}
    duration = int(os.getenv("LOAD_SECONDS", "30"))
    print(run("client", "python", "/traffic.py", str(duration), timeout=duration + 10))
    time.sleep(4)
    for host, (pid, files, memory) in before.items():
        current, count, rss = resources(host)
        assert (current, count) == (pid, files), (host, before, current, count)
        assert rss < memory + 8192, (host, memory, rss)
    run("client", "python", "/traffic.py", "legacy")


setup()
discovery()
identical_publishers()
disruption()
endurance()
print("All integration scenarios passed")
