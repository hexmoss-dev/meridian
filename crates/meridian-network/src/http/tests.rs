use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
};

use super::*;

fn serving(answer: Vec<u8>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("its address");
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("a request");
        let mut request = [0; 4096];
        let _ = stream.read(&mut request);
        let _ = stream.write_all(&answer);
        thread::sleep(Duration::from_secs(2));
    });
    format!("http://{address}/cover")
}

fn holding(body: &[u8]) -> Vec<u8> {
    let mut answer =
        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
    answer.extend_from_slice(body);
    answer
}

const STALLED: Duration = Duration::from_millis(200);

#[test]
fn what_an_address_holds_is_fetched_up_to_its_most() {
    let fetched = fetch(&serving(holding(&[1; 100])), 100, STALLED).expect("all of it");
    assert_eq!(fetched, vec![1; 100]);
    assert!(fetch(&serving(holding(&[1; 101])), 100, STALLED).is_err());
}

#[test]
fn a_fetch_ends_once_nothing_more_comes() {
    let cut = b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nfirst".to_vec();
    let started = std::time::Instant::now();
    assert!(fetch(&serving(cut), 1000, STALLED).is_err());
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn an_answer_other_than_success_is_not_taken() {
    let missing = b"HTTP/1.1 404 Not Found\r\nContent-Length: 4\r\n\r\ngone".to_vec();
    assert!(fetch(&serving(missing), 1000, STALLED).is_err());
}

#[test]
fn an_https_agent_refuses_plain_http_without_connecting() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    listener.set_nonblocking(true).expect("nonblocking");
    let address = listener.local_addr().expect("its address");
    let client = agent("https://example.invalid/cover", STALLED);
    let error = client
        .get(format!("http://{address}/cover"))
        .call()
        .expect_err("plain http refused");
    assert!(
        matches!(error, ureq::Error::RequireHttpsOnly(_)),
        "{error:?}"
    );
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
}

#[test]
fn a_slow_drip_fetch_stops_at_the_global_timeout() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("its address");
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("a request");
        let mut request = [0; 4096];
        let _ = stream.read(&mut request);
        if stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 45\r\n\r\n")
            .is_err()
        {
            return;
        }
        for _ in 0..45 {
            thread::sleep(Duration::from_millis(40));
            if stream.write_all(b"a").is_err() {
                break;
            }
        }
    });
    let url = format!("http://{address}/drip");
    let started = std::time::Instant::now();
    let outcome = fetch(&url, 1000, STALLED);
    assert!(
        outcome.is_err(),
        "slow-drip fetch should hit global timeout"
    );
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "{:?}",
        started.elapsed()
    );
    let _ = server.join();
}

#[test]
fn tls_config_reuses_cached_provider() {
    use std::hash::{DefaultHasher, Hash as _, Hasher as _};

    let hash_of = |config: &ureq::tls::TlsConfig| {
        let mut hasher = DefaultHasher::new();
        config.hash(&mut hasher);
        hasher.finish()
    };
    let first = tls_config();
    let second = tls_config();
    assert_eq!(hash_of(&first), hash_of(&second));
}
