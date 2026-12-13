//! One pinned load process for the actor HTTPS comparison.
use rustls::{
    ClientConfig, RootCertStore,
    pki_types::{CertificateDer, ServerName, pem::PemObject},
};
use std::{
    env, io,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
    sync::Barrier,
    task::JoinSet,
};
use tokio_rustls::{TlsConnector, client::TlsStream};

type Error = Box<dyn std::error::Error + Send + Sync>;

struct Work {
    req: Vec<u8>,
    body: Vec<u8>,
    count: usize,
}

async fn exchange(
    s: &mut BufReader<TlsStream<TcpStream>>,
    w: &Work,
    line: &mut String,
    body: &mut [u8],
) -> Result<(), Error> {
    s.get_mut().write_all(&w.req).await?;
    s.get_mut().flush().await?;
    line.clear();
    s.read_line(line).await?;
    if !line.starts_with("HTTP/1.1 200 ") {
        return Err(format!("invalid status {line:?}").into());
    }
    let mut length = None;
    loop {
        line.clear();
        if s.read_line(line).await? == 0 {
            return Err("unexpected EOF".into());
        }
        if line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("Content-Length")
        {
            if length.is_some() {
                return Err("duplicate content length".into());
            }
            length = Some(value.trim().parse::<usize>()?);
        }
    }
    if length != Some(w.body.len()) {
        return Err("incorrect content length".into());
    }
    s.read_exact(body).await?;
    if body != w.body {
        return Err("incorrect response body".into());
    }
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Error> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [port, path, lanes, count, ca, rest @ ..] = args.as_slice() else {
        return Err("usage: load PORT ROUTE LANES COUNT CA_FILE [SAMPLES]".into());
    };
    let port: u16 = port.parse()?;
    let lanes: usize = lanes.parse()?;
    let count: usize = count.parse()?;
    if lanes == 0 || count == 0 {
        return Err("lanes and count must be positive".into());
    }
    // Optional latency sampling leaves the normal throughput loop untimed.
    const WARMUP: usize = 50;
    let sample_count = match rest {
        [] => 0,
        [n] => {
            let n = n.parse::<usize>()?;
            if n == 0 || n >= count.saturating_sub(WARMUP) {
                return Err("leave room for warmup and at least one trailing request".into());
            }
            n
        }
        _ => return Err("expected at most one sample count".into()),
    };
    let body = match path.as_str() {
        "/" => b"hello, world\n".to_vec(),
        "/16k" => vec![b'x'; 16384],
        "/echo" => vec![b'p'; 1024],
        _ => return Err("unknown route".into()),
    };
    let mut req = if path == "/echo" {
        b"POST /echo HTTP/1.1\r\nHost: localhost\r\nContent-Length: 1024\r\n\r\n".to_vec()
    } else if env::var("BENCH_SIX_HEADERS").as_deref() == Ok("1") {
        format!(
            "GET {path} HTTP/1.1\r\nhost: localhost\r\n\
             User-Agent: Test/1.0 (Linux x86_64)\r\n\
             Accept: text/plain, */*\r\n\
             accept-encoding: gzip, deflate, br\r\n\
             Connection: keep-alive\r\n\
             X-Request-ID: 0123456789abcdef0123456789abcdef\r\n\r\n"
        )
        .into_bytes()
    } else {
        format!("GET {} HTTP/1.1\r\nHost: localhost\r\n\r\n", path).into_bytes()
    };
    if path == "/echo" {
        req.extend_from_slice(&body)
    }
    let work = Arc::new(Work { req, body, count });
    let mut roots = RootCertStore::empty();
    roots.add(CertificateDer::from_pem_file(ca)?)?;
    let client = TlsConnector::from(Arc::new(
        ClientConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
            .with_root_certificates(roots)
            .with_no_client_auth(),
    ));
    let start = Arc::new(Barrier::new(lanes + 1));
    let end = Arc::new(Barrier::new(lanes + 1));
    let close = Arc::new(Barrier::new(lanes + 1));
    let mut tasks = JoinSet::new();
    let sampled = Arc::new(AtomicUsize::new(0));
    let first_finish = Arc::new(OnceLock::new());
    for _ in 0..lanes {
        let socket = TcpStream::connect(("127.0.0.1", port)).await?;
        socket.set_nodelay(true)?;
        let mut s = BufReader::new(
            client
                .connect(ServerName::try_from("localhost")?, socket)
                .await?,
        );
        let mut line = String::new();
        let mut body = vec![0; work.body.len()];
        exchange(&mut s, &work, &mut line, &mut body).await?;
        let (w, b, e, c) = (work.clone(), start.clone(), end.clone(), close.clone());
        let first = first_finish.clone();
        let completed = sampled.clone();
        let mut latencies = Vec::with_capacity(sample_count);
        tasks.spawn(async move {
            b.wait().await;
            let mut remaining = w.count;
            if sample_count != 0 {
                for _ in 0..WARMUP {
                    exchange(&mut s, &w, &mut line, &mut body).await?;
                }
                for _ in 0..sample_count {
                    let before = Instant::now();
                    exchange(&mut s, &w, &mut line, &mut body).await?;
                    latencies.push(before.elapsed());
                }
                // Signal without stalling faster lanes at a barrier.
                if completed.fetch_add(1, Ordering::Relaxed) + 1 == lanes {
                    println!("sampled");
                }
                remaining -= WARMUP + sample_count;
            }
            for _ in 0..remaining {
                exchange(&mut s, &w, &mut line, &mut body).await?;
            }
            // A mixed-load probe needs the end of full concurrency. The
            // barrier only tells us when the slowest lane has finished.
            first.get_or_init(Instant::now);
            e.wait().await;
            c.wait().await;
            s.get_mut().shutdown().await?;
            Ok::<_, Error>(latencies)
        });
    }
    println!("ready");
    io::stdin().read_line(&mut String::new())?;
    let started = Instant::now();
    start.wait().await;
    tokio::select! {
        _ = end.wait() => {},
        exit = tasks.join_next() => return Err(format!("premature lane exit: {exit:?}").into()),
    }
    let first = first_finish.get().expect("all lanes reached the barrier");
    println!(
        "done {} {} {}",
        count * lanes,
        started.elapsed().as_nanos(),
        first.duration_since(started).as_nanos()
    );
    io::stdin().read_line(&mut String::new())?;
    close.wait().await;
    let mut samples = Vec::new();
    while let Some(done) = tasks.join_next().await {
        samples.extend(done??);
    }
    if let Some([p50, p99, max]) = summary_ns(&mut samples) {
        println!("latency {} {p50} {p99} {max}", samples.len());
    }
    Ok(())
}

fn summary_ns(samples: &mut [Duration]) -> Option<[u128; 3]> {
    if samples.is_empty() {
        return None;
    }
    samples.sort_unstable();
    // Nearest rank, using the same convention as the Python probe.
    Some(
        [50, 99, 100].map(|percent: usize| samples[(samples.len() * percent - 1) / 100].as_nanos()),
    )
}

#[test]
fn latency_sorts_and_rounds_ranks_up() {
    assert_eq!(summary_ns(&mut []), None);
    let mut samples: Vec<_> = (1..=100).rev().map(Duration::from_nanos).collect();
    assert_eq!(summary_ns(&mut samples), Some([50, 99, 100]));
    samples.push(Duration::from_nanos(101));
    assert_eq!(summary_ns(&mut samples), Some([51, 100, 101]));
}
