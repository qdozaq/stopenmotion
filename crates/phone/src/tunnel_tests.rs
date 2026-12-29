use std::process::Command;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use super::*;
use crate::testing::{FakeCloudflared, is_running, until};

const SOON: Duration = Duration::from_secs(10);

fn start(fake: &FakeCloudflared) -> (Tunnel, Receiver<TunnelNews>) {
    let (send, news) = channel();
    let tunnel = Tunnel::start(&fake.program(), 1234, move |n| drop(send.send(n))).unwrap();
    (tunnel, news)
}

fn wait_for_end(fake: &FakeCloudflared, seconds: u64) {
    let (pid, _) = fake.starts().pop().expect("a start");
    until("the end of cloudflared", seconds, || (!is_running(pid)).then_some(()));
}

#[test]
fn finds_the_address() {
    let find = |log: &str| find_address(log);
    let good = Some("https://a-b2-c.trycloudflare.com".to_owned());
    assert_eq!(find("INF |  https://a-b2-c.trycloudflare.com    |"), good);
    assert_eq!(find("https://a-b2-c.trycloudflare.com\n"), good);
    assert_eq!(find("https://developers.cloudflare.com/x https://a-b2-c.trycloudflare.com/ "), good);
    // Perhaps not all of it has arrived.
    assert_eq!(find("https://a-b2-c.trycloudflare.com"), None);
    assert_eq!(find("https://a-b2-c.trycloudflare.com.evil.example/"), None);
    assert_eq!(find("https://evil.example/.trycloudflare.com/"), None);
    assert_eq!(find("Post \"https://api.trycloudflare.com/tunnel\": no such host"), None);
    assert_eq!(find("http://a.trycloudflare.com/"), None);
    assert_eq!(find("https://.trycloudflare.com/"), None);
}

#[test]
fn is_ready_only_when_there_is_a_connection() {
    let fake = FakeCloudflared::new(
        "ready",
        "address one-two-three; while [ ! -e go ]; do sleep 0.05; done; registered; stay",
    );
    let (tunnel, news) = start(&fake);
    assert!(news.recv_timeout(Duration::from_millis(700)).is_err());
    std::fs::write(fake.folder.join("go"), "").unwrap();
    let address = "https://one-two-three.trycloudflare.com".to_owned();
    assert_eq!(news.recv_timeout(SOON).unwrap(), TunnelNews::Ready(address));
    let (_, arguments) = fake.starts().pop().unwrap();
    assert_eq!(
        arguments,
        "tunnel --config /dev/null --no-autoupdate --url http://127.0.0.1:1234 \
         --metrics 127.0.0.1:0 --grace-period 1s --loglevel info --output default"
    );
    let asked = Instant::now();
    drop(tunnel);
    assert!(asked.elapsed() < Duration::from_millis(100), "dropping has to be quick");
    wait_for_end(&fake, 3);
    assert_eq!(news.recv_timeout(SOON).unwrap(), TunnelNews::Gone);
}

#[test]
fn tells_when_it_fails_or_dies() {
    let fake = FakeCloudflared::new(
        "fails",
        "echo 'ERR failed to request quick Tunnel: Post \"https://api.trycloudflare.com/tunnel\": no such host' >&2; exit 1",
    );
    let (_tunnel, news) = start(&fake);
    assert_eq!(news.recv_timeout(SOON).unwrap(), TunnelNews::Gone);

    let fake = FakeCloudflared::new("dies", "address a; registered; sleep 0.3; exit 1");
    let (_tunnel, news) = start(&fake);
    assert!(matches!(news.recv_timeout(SOON).unwrap(), TunnelNews::Ready(_)));
    assert_eq!(news.recv_timeout(SOON).unwrap(), TunnelNews::Gone);

    let (send, news) = channel();
    let missing = Path::new("/nowhere/cloudflared");
    // The shell starts, so this is not an error at once.
    let tunnel = Tunnel::start(missing, 1, move |n| drop(send.send(n)));
    assert_eq!(news.recv_timeout(SOON).unwrap(), TunnelNews::Gone);
    drop(tunnel);
}

#[test]
fn one_that_does_not_want_to_end_is_forced() {
    let fake = FakeCloudflared::new("stubborn", "trap '' TERM INT HUP; address a; registered; stay");
    let (tunnel, news) = start(&fake);
    news.recv_timeout(SOON).unwrap();
    drop(tunnel);
    wait_for_end(&fake, 5);
}

#[test]
fn a_flood_of_output_does_no_harm() {
    let fake = FakeCloudflared::new(
        "flood",
        "head -c 3000000 /dev/zero | tr '\\0' 'x' >&2; echo >&2; address a; registered; head -c 3000000 /dev/zero >&2; stay",
    );
    let (_tunnel, news) = start(&fake);
    assert!(matches!(news.recv_timeout(SOON).unwrap(), TunnelNews::Ready(_)));
}

/// Not a test but a program that has a tunnel, for the next test.
#[test]
#[ignore = "started by another test"]
fn holds_a_tunnel() {
    let Some(program) = std::env::var_os("FAKE_CLOUDFLARED") else { return };
    let _tunnel = Tunnel::start(Path::new(&program), 1, |_| {}).unwrap();
    std::thread::sleep(Duration::from_secs(60));
}

#[test]
fn does_not_outlive_us_even_when_we_are_killed() {
    let fake = FakeCloudflared::new("orphan", "env > environment; trap '' HUP INT; address a; registered; stay");
    let mut us = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "tunnel::tests::holds_a_tunnel", "--ignored"])
        .env("FAKE_CLOUDFLARED", fake.program())
        .env("TUNNEL_TOKEN", "of the user")
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let (pid, _) = until("a start", 10, || fake.starts().pop());
    std::thread::sleep(Duration::from_millis(300));
    assert!(is_running(pid));
    us.kill().unwrap();
    us.wait().unwrap();
    wait_for_end(&fake, 5);
    let environment = std::fs::read_to_string(fake.folder.join("environment")).unwrap();
    assert!(environment.contains("FAKE_CLOUDFLARED") && !environment.contains("TUNNEL_TOKEN"));
    // The shell in between goes as well.
    let program = fake.program().display().to_string();
    until("the end of the shell", 5, || {
        let all = Command::new("ps").args(["-axo", "args="]).output().unwrap();
        (!String::from_utf8_lossy(&all.stdout).contains(&program)).then_some(())
    });
}
