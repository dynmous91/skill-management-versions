//! Transport checks over real sockets, against a server on this machine. Kept apart from the offline suites because
//! some machines do not allow a listener. What an import does with the answers is covered offline.
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

type Files = BTreeMap<String, (u16, String, Vec<u8>)>;

struct Web {
    base: String,
    files: std::sync::Arc<std::sync::Mutex<Files>>,
    hits: std::sync::Arc<AtomicUsize>,
}

impl Web {
    fn new() -> Web {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap_or_else(|e| panic!("BLOCKED: this machine does not allow a local listener: {e}"));
        let base = format!("http://{}", l.local_addr().unwrap());
        let files = std::sync::Arc::new(std::sync::Mutex::new(Files::new()));
        let f = files.clone();
        let hits = std::sync::Arc::new(AtomicUsize::new(0));
        let h2 = hits.clone();
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let mut c = c;
                h2.fetch_add(1, Ordering::SeqCst);
                let (mut buf, mut n) = ([0u8; 4096], 0);
                while !buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                    match c.read(&mut buf[n..]) {
                        Ok(0) | Err(_) => break,
                        Ok(k) => n += k,
                    }
                }
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let path = req.split(' ').nth(1).unwrap_or("").to_owned();
                let (s, h, b) = f.lock().unwrap().get(&path).cloned().unwrap_or((404, String::new(), vec![]));
                let _ = write!(c, "HTTP/1.1 {s} X\r\nContent-Length: {}\r\nConnection: close\r\n{h}\r\n", b.len());
                let _ = c.write_all(&b);
            }
        });
        Web { base, files, hits }
    }
    fn set(&self, path: &str, status: u16, header: &str, body: impl Into<Vec<u8>>) {
        self.files.lock().unwrap().insert(path.into(), (status, header.into(), body.into()));
    }
}

/// Exit code and result of importing one address.
fn import(w: &Web, url: &str) -> (i32, Value) {
    let d = tempfile::tempdir().unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_svm"))
        .args(["import", url, "--description", "d", "--json"])
        .current_dir(&d)
        .env_clear()
        .env("HOME", d.path())
        .env("SVM_HOME", d.path().join("svm"))
        .env("SVM_TEST_BASE", &w.base)
        .output()
        .unwrap();
    (o.status.code().unwrap(), serde_json::from_slice(&o.stdout).unwrap())
}

#[test]
fn text_and_redirects() {
    let w = Web::new();
    w.set("/a.md", 200, "Content-Type: text/plain\r\n", "Check errors.");
    w.set("/old", 302, "Location: /a.md\r\n", "");
    for p in ["/a.md", "/old"] {
        let (c, v) = import(&w, &format!("{}{p}", w.base));
        assert!(c == 4 && v["data"]["preview"].as_str().unwrap().contains("Check errors."), "{v}");
    }
    w.set("/html", 200, "Content-Type: text/html\r\n", "<html>");
    w.set("/big", 200, "", vec![b'a'; 1024 * 1024 + 10]);
    w.set("/inside", 302, "Location: http://169.254.169.254/latest\r\n", "");
    w.set("/loop", 302, "Location: /loop\r\n", "");
    for (p, code) in [("/html", 2), ("/big", 2), ("/inside", 2), ("/loop", 6), ("/none", 6)] {
        assert_eq!(import(&w, &format!("{}{p}", w.base)).0, code, "{p}");
    }
}

#[test]
fn a_server_error_is_retried_and_a_refused_connection_is_reported() {
    let w = Web::new();
    w.set("/down", 503, "", "");
    assert_eq!(import(&w, &format!("{}/down", w.base)).0, 6);
    assert_eq!(w.hits.load(Ordering::SeqCst), 3);
    // Port 9 on loopback: allowed by the test switch only when the address starts with the fixture's.
    let gone = Web { base: "http://127.0.0.1:9".into(), files: Default::default(), hits: Default::default() };
    let (c, v) = import(&gone, "http://127.0.0.1:9/x");
    assert!(c == 6 && v["message"].as_str().unwrap().contains("could not read"), "{v}");
}
