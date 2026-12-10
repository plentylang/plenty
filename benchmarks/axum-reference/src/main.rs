use axum::{
    Router,
    body::Bytes,
    extract::Request,
    http::header::CONTENT_TYPE,
    middleware::{self, Next},
    routing::{get, post},
};
use hyper_util::{rt::TokioIo, service::TowerToHyperService};
use rustls::{
    ServerConfig,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
};
use std::{
    env,
    error::Error,
    sync::Arc,
    sync::atomic::{AtomicU64, Ordering},
};
use tokio::{net::TcpListener, sync::Notify, task::JoinSet};
use tokio_rustls::TlsAcceptor;

fn main() -> Result<(), Box<dyn Error>> {
    let workers = env::var("WORKERS")
        .unwrap_or_else(|_| "1".into())
        .parse::<std::num::NonZeroUsize>()?;
    let mut builder = if workers.get() == 1 {
        tokio::runtime::Builder::new_current_thread()
    } else {
        let mut builder = tokio::runtime::Builder::new_multi_thread();
        builder.worker_threads(workers.get());
        builder
    };
    builder.enable_all().build()?.block_on(serve())
}

async fn serve() -> Result<(), Box<dyn Error>> {
    let certs = CertificateDer::pem_file_iter(env::var("CERT")?)?.collect::<Result<Vec<_>, _>>()?;
    let key = PrivateKeyDer::from_pem_file(env::var("KEY")?)?;
    let tls = TlsAcceptor::from(Arc::new(
        ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(certs, key)?,
    ));
    let stop = Arc::new(Notify::new());
    let signal = stop.clone();
    let requests = Arc::new(AtomicU64::new(0));
    let counter = requests.clone();
    let app = Router::new()
        .route(
            "/",
            get(async || ([(CONTENT_TYPE, "text/plain")], "hello, world\n")),
        )
        .route("/16k", get(async || Bytes::from_static(&[b'x'; 16384])))
        .route("/echo", post(async |body: Bytes| body))
        .route(
            "/stop",
            get(async move || {
                signal.notify_one();
                "stopping"
            }),
        )
        .layer(middleware::from_fn(move |request: Request, next: Next| {
            counter.fetch_add(1, Ordering::Relaxed);
            async move { next.run(request).await }
        }));
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    println!("port {}", listener.local_addr()?.port());
    let mut connections = JoinSet::<Result<(), Box<dyn Error + Send + Sync>>>::new();
    let mut accepted = 0;
    let mut errors = 0;
    loop {
        tokio::select! {
            _ = stop.notified() => break,
            Some(result) = connections.join_next() => { if result?.is_err() { errors += 1; } }
            socket = listener.accept() => {
                let (socket, _) = socket?;
                socket.set_nodelay(true)?;
                let tls = tls.clone();
                let service = TowerToHyperService::new(app.clone());
                accepted += 1;
                connections.spawn(async move {
                    let stream = tls.accept(socket).await?;
                    hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), service).await?;
                    Ok::<_, Box<dyn Error + Send + Sync>>(())
                });
            }
        }
    }
    while let Some(result) = connections.join_next().await {
        if result?.is_err() {
            errors += 1;
        }
    }
    println!(
        "connections {accepted} requests {} rejected 0 errors {errors}",
        requests.load(Ordering::Relaxed)
    );
    Ok(())
}
