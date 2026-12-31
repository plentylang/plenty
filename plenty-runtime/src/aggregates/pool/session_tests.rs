//! Sessions against a rustls server over a socket pair. Only a linked program
//! can recover from an exhausted arena, which `src/pool.rs` tests.
use super::super::registry::{Rest, Secured};
use super::super::{READY, WAIT_READ, WAIT_WRITE};
use super::*;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::{HandshakeKind, RootCertStore, ServerConfig, ServerConnection};
use std::net::Shutdown;
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixDatagram, UnixStream};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../tests/fixtures/tls/");

fn certificate(name: &str) -> CertificateDer<'static> {
    CertificateDer::from_pem_file(format!("{FIXTURES}{name}")).unwrap()
}

#[expect(
    deprecated,
    reason = "Plenty uses rustls's ring provider, which does not offer post-quantum key exchange"
)]
fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn client(arena: usize) -> Arc<Client> {
    let mut roots = RootCertStore::empty();
    roots.add(certificate("ca.pem")).unwrap();
    let config = ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let name = ServerName::try_from("localhost").unwrap();
    Arc::new(Client::new(&config, name, arena))
}

/// A server that sends session tickets, and `extra` certificates after its own.
fn server(version: &'static rustls::SupportedProtocolVersion, extra: usize) -> Arc<ServerConfig> {
    let mut chain = vec![certificate("leaf.pem")];
    chain.extend(std::iter::repeat_n(certificate("ca.pem"), extra));
    let key = PrivateKeyDer::from_pem_file(format!("{FIXTURES}leaf.key")).unwrap();
    let config = ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[version])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(chain, key)
        .unwrap();
    Arc::new(config)
}

/// The server's end. Its socket never blocks.
struct Peer {
    connection: ServerConnection,
    socket: UnixStream,
}

impl Peer {
    /// Exchanges whatever is ready; false once the client has gone.
    fn turn(&mut self) -> bool {
        loop {
            match self.connection.read_tls(&mut self.socket) {
                Ok(0) => return false,
                Ok(_) => {
                    if self.connection.process_new_packets().is_err() {
                        return false;
                    }
                }
                Err(error) => {
                    if !blocked(&error) {
                        return false;
                    }
                    break;
                }
            }
        }
        self.push()
    }

    fn push(&mut self) -> bool {
        while self.connection.wants_write() {
            match self.connection.write_tls(&mut self.socket) {
                Ok(_) => {}
                Err(error) => return blocked(&error),
            }
        }
        true
    }

    /// Closes the connection. A child that another test is starting can hold a
    /// copy of the socket until it execs, which only a shutdown overrides.
    fn leave(self) {
        self.socket.shutdown(Shutdown::Both).unwrap();
    }

    fn say(&mut self, data: &[u8]) {
        self.connection.writer().write_all(data).unwrap();
        assert!(self.push());
    }

    fn heard(&mut self) -> Vec<u8> {
        self.turn();
        let mut data = Vec::new();
        drop(self.connection.reader().read_to_end(&mut data));
        data
    }
}

fn pair(
    client: &Arc<Client>,
    config: Arc<ServerConfig>,
) -> Result<(Session, UnixStream, Peer), i64> {
    let (ours, theirs) = UnixStream::pair().unwrap();
    theirs.set_nonblocking(true).unwrap();
    let peer = Peer {
        connection: ServerConnection::new(config).unwrap(),
        socket: theirs,
    };
    Ok((Session::new(client.clone())?, ours, peer))
}

fn shake(session: &mut Session, socket: &UnixStream, peer: &mut Peer) -> Result<(), Fault> {
    loop {
        match session.handshake(socket.as_raw_fd())? {
            READY => break,
            WAIT_READ | WAIT_WRITE => {
                peer.turn();
            }
            other => panic!("handshake returned {other}"),
        }
    }
    peer.turn();
    Ok(())
}

fn connected(client: &Arc<Client>, config: Arc<ServerConfig>) -> (Session, UnixStream, Peer) {
    let (mut session, socket, mut peer) = pair(client, config).unwrap();
    assert!(shake(&mut session, &socket, &mut peer).is_ok());
    (session, socket, peer)
}

fn waits(result: Result<i64, Fault>) -> bool {
    matches!(result, Err(Fault::Io(error)) if blocked(&error))
}

/// Sends `data` both ways and checks it.
fn exchange(
    session: &mut Session,
    socket: &UnixStream,
    peer: &mut Peer,
    data: &[u8],
) -> Result<(), Fault> {
    let fd = socket.as_raw_fd();
    let (mut at, mut heard) = (0, Vec::new());
    while at < data.len() {
        match session.write(fd, &data[at..]) {
            Ok(count) => at += count as usize,
            Err(Fault::Io(error)) if blocked(&error) => {}
            Err(error) => return Err(error),
        }
        heard.extend(peer.heard());
    }
    assert!(heard == data);
    let (mut target, mut got) = (vec![0; 5000], Vec::<u8>::new());
    for part in data.chunks(FRAGMENT) {
        peer.say(part);
        while got.len() < data.len() {
            match session.read(fd, &mut target) {
                Ok(count) => got.extend(&target[..count as usize]),
                Err(Fault::Io(error)) if blocked(&error) => {
                    if !peer.connection.wants_write() {
                        break;
                    }
                    peer.push();
                }
                Err(error) => return Err(error),
            }
        }
    }
    assert!(got == data);
    Ok(())
}

fn pattern(size: usize) -> Vec<u8> {
    (0..size).map(|i| (i * 7 + i / 251) as u8).collect()
}

/// The largest certificate chain that rustls accepts, then full records both
/// ways. The arena must leave at least the margin its comment claims.
#[test]
fn the_arena_covers_the_largest_session() {
    // rustls limits a handshake message to 65,535 bytes.
    let extra = (65535 - certificate("leaf.pem").len() - 64) / (certificate("ca.pem").len() + 8);
    for version in [&rustls::version::TLS13, &rustls::version::TLS12] {
        let client = client(8 << 20);
        let (mut session, socket, mut peer) = connected(&client, server(version, extra));
        let start = session.arena.high_water();
        for _ in 0..20 {
            assert!(exchange(&mut session, &socket, &mut peer, &pattern(200_000)).is_ok());
        }
        let used = session.arena.high_water();
        println!("{version:?}: handshake {start}, data {used}");
        assert!(used * 2 <= ARENA, "{version:?} used {used}");
    }
}

#[test]
fn sessions_leave_nothing_in_the_shared_configuration() {
    let client = client(ARENA);
    for version in [&rustls::version::TLS13, &rustls::version::TLS12] {
        // The server offers tickets and would accept them.
        let config = server(version, 0);
        for _ in 0..3 {
            let (mut session, socket, mut peer) = connected(&client, config.clone());
            assert!(exchange(&mut session, &socket, &mut peer, b"hello").is_ok());
            assert_eq!(
                peer.connection.handshake_kind(),
                Some(HandshakeKind::Full),
                "resumption must stay disabled"
            );
        }
    }
    assert_eq!(Arc::strong_count(&client.config), 1);
    assert_eq!(Arc::strong_count(&client.store), 2);
}

/// A call that runs out of memory never drops its references.
#[test]
fn references_of_abandoned_calls_end_with_the_pool() {
    let client = client(ARENA);
    let config = Arc::downgrade(&client.config);
    let store = Arc::downgrade(&client.store);
    std::mem::forget((client.config.clone(), client.store.clone()));
    let (session, ..) = connected(&client, server(&rustls::version::TLS13, 0));
    drop(client);
    assert!(config.upgrade().is_some());
    drop(session);
    assert!(config.upgrade().is_none() && store.upgrade().is_none());
}

#[test]
fn an_idle_connection_may_receive_only_control_records() {
    let client = client(ARENA);
    let config = server(&rustls::version::TLS13, 0);
    let connect = || connected(&client, config.clone());

    // Session tickets, then a request for new keys, which needs a reply.
    let (mut session, socket, mut peer) = connect();
    let fd = socket.as_raw_fd();
    assert!(session.quiet(fd));
    peer.connection.refresh_traffic_keys().unwrap();
    assert!(peer.push());
    assert!(session.quiet(fd) && !session.unsent);
    assert!(exchange(&mut session, &socket, &mut peer, b"works").is_ok());
    assert!(session.quiet(fd));

    peer.say(b"late");
    assert!(!session.quiet(fd));
    assert_eq!(session.rest(), Rest::Data);

    let (mut session, socket, mut peer) = connect();
    peer.connection.send_close_notify();
    assert!(peer.push());
    assert!(!session.quiet(socket.as_raw_fd()));

    let (mut session, socket, peer) = connect();
    peer.leave();
    assert!(!session.quiet(socket.as_raw_fd()));

    // Part of a record.
    let (mut session, socket, mut peer) = connect();
    peer.socket.write_all(&[23, 3, 3]).unwrap();
    assert!(!session.quiet(socket.as_raw_fd()));

    // An unencrypted record.
    let (mut session, socket, mut peer) = connect();
    peer.socket.write_all(&[23, 3, 3, 0, 1, 0]).unwrap();
    assert!(!session.quiet(socket.as_raw_fd()));
}

/// All input arrives in one piece: a reply, then what the case adds. A client
/// whose buffer has room for only the reply leaves the rest in the session.
#[test]
fn what_follows_the_last_reply_decides_about_reuse() {
    let more = |peer: &mut Peer| peer.say(b" more");
    let close = |peer: &mut Peer| {
        peer.connection.send_close_notify();
        assert!(peer.push());
    };
    let garbage = |peer: &mut Peer| peer.socket.write_all(&[23, 3, 3, 0, 1, 0]).unwrap();
    let part = |peer: &mut Peer| peer.socket.write_all(&[23, 3, 3]).unwrap();
    type Steps<'a> = &'a [&'a dyn Fn(&mut Peer)];
    // The steps, the data, what is left after a read with room and after one
    // without, and whether the idle check then keeps the connection.
    type Case<'a> = (Steps<'a>, &'a [u8], Rest, Rest, bool);
    let cases: [Case; 7] = [
        (&[], b"reply", Rest::Nothing, Rest::Nothing, true),
        (&[&part], b"reply", Rest::Nothing, Rest::Nothing, false),
        (&[&close], b"reply", Rest::End, Rest::End, false),
        (&[&garbage], b"reply", Rest::End, Rest::End, false),
        (&[&more], b"reply more", Rest::Nothing, Rest::Data, true),
        (
            &[&more, &close],
            b"reply more",
            Rest::End,
            Rest::Data,
            false,
        ),
        (
            &[&more, &garbage],
            b"reply more",
            Rest::End,
            Rest::Data,
            false,
        ),
    ];
    let client = client(ARENA);
    for version in [&rustls::version::TLS13, &rustls::version::TLS12] {
        let config = server(version, 0);
        for (case, &(steps, all, roomy, tight, kept)) in cases.iter().enumerate() {
            for (size, rest) in [(16, roomy), (5, tight)] {
                let (mut session, socket, mut peer) = connected(&client, config.clone());
                let fd = socket.as_raw_fd();
                peer.say(b"reply");
                for step in steps {
                    step(&mut peer);
                }
                let mut target = vec![0; size];
                let count = session.read(fd, &mut target).ok().unwrap() as usize;
                assert_eq!(&target[..count], &all[..size.min(all.len())]);
                assert_eq!(session.rest(), rest, "{version:?} case {case} size {size}");
                let quiet = kept && rest != Rest::Data;
                assert_eq!(
                    session.quiet(fd),
                    quiet,
                    "{version:?} case {case} size {size}"
                );
            }
        }
    }
}

/// A failure behind data is reported by the read after it, and again later.
#[test]
fn a_failure_does_not_withhold_the_data_before_it() {
    let client = client(ARENA);
    let (mut session, socket, mut peer) = connected(&client, server(&rustls::version::TLS13, 0));
    let fd = socket.as_raw_fd();
    peer.say(b"last");
    // Not a record: the framing ends here.
    peer.socket.write_all(&[99; 8]).unwrap();
    let mut target = [0; 16];
    assert!(matches!(session.read(fd, &mut target), Ok(4)));
    for _ in 0..2 {
        assert!(matches!(
            session.read(fd, &mut target),
            Err(Fault::Tls(PROTOCOL))
        ));
    }
}

#[test]
fn input_ends_only_with_close_notify() {
    let client = client(ARENA);
    let config = server(&rustls::version::TLS13, 0);
    let (mut session, socket, mut peer) = connected(&client, config.clone());
    let fd = socket.as_raw_fd();
    let mut target = [0; 16];
    peer.say(b"last");
    peer.connection.send_close_notify();
    assert!(peer.push());
    assert!(matches!(session.read(fd, &mut target), Ok(4)));
    assert!(matches!(session.read(fd, &mut target), Ok(0)));
    assert!(matches!(session.read(fd, &mut target), Ok(0)));

    let (mut session, socket, mut peer) = connected(&client, config.clone());
    peer.say(b"last");
    peer.leave();
    let fd = socket.as_raw_fd();
    assert!(matches!(session.read(fd, &mut target), Ok(4)));
    assert!(matches!(
        session.read(fd, &mut target),
        Err(Fault::Tls(TRUNCATED))
    ));

    // The other way round, `finish` sends one.
    let (mut session, socket, mut peer) = connected(&client, config);
    session.finish(socket.as_raw_fd());
    peer.turn();
    let mut rest = Vec::new();
    assert_eq!(peer.connection.reader().read_to_end(&mut rest).unwrap(), 0);
}

/// A peer that sends no TLS gets one alert, and the client one error.
#[test]
fn bytes_that_are_not_records_are_refused() {
    let client = client(ARENA);
    for input in [
        &b"HTTP/1.1 400 Bad Request\r\n\r\n"[..],
        &[22, 3, 3, 255, 255],
    ] {
        let (mut session, socket, mut peer) =
            pair(&client, server(&rustls::version::TLS13, 0)).unwrap();
        peer.socket.write_all(input).unwrap();
        assert!(matches!(
            session.handshake(socket.as_raw_fd()),
            Err(Fault::Tls(PROTOCOL))
        ));
    }
}

/// While the socket is full, a write that is repeated sends its data once.
#[test]
fn a_blocked_write_resumes_where_it_stopped() {
    let client = client(ARENA);
    let (mut session, socket, mut peer) = connected(&client, server(&rustls::version::TLS13, 0));
    let fd = socket.as_raw_fd();
    let data = pattern(3_000_000);
    let mut at = 0;
    while let Ok(count) = session.write(fd, &data[at..]) {
        at += count as usize;
    }
    assert!(at < data.len() && session.accepted > 0);
    assert!(waits(session.write(fd, &data[at..])));
    // An idle connection cannot have unsent data.
    assert!(!session.quiet(fd));
    let mut heard = peer.heard();
    while at < data.len() {
        match session.write(fd, &data[at..]) {
            Ok(count) => at += count as usize,
            Err(error) => assert!(waits(Err(error))),
        }
        heard.extend(peer.heard());
    }
    assert!(heard == data);
}

/// The caller waits for the socket after an attempt, so a record that has
/// arrived whole must be reported even if it took every read that one call
/// makes.
#[test]
fn a_record_that_arrives_in_pieces_is_read_without_more_input() {
    let client = client(ARENA);
    let (mut session, socket, mut peer) = connected(&client, server(&rustls::version::TLS13, 0));
    let mut target = [0; 16];
    // The session tickets come first.
    assert!(waits(session.read(socket.as_raw_fd(), &mut target)));
    peer.connection.writer().write_all(b"whole").unwrap();
    let mut record = Vec::new();
    peer.connection.write_tls(&mut record).unwrap();
    // Datagrams keep their bounds, so each read gets one piece.
    let (ours, theirs) = UnixDatagram::pair().unwrap();
    for piece in record.chunks(record.len().div_ceil(ATTEMPTS)) {
        theirs.send(piece).unwrap();
    }
    assert!(matches!(session.read(ours.as_raw_fd(), &mut target), Ok(5)));
    assert_eq!(&target[..5], b"whole");
    assert!(waits(session.read(ours.as_raw_fd(), &mut target)));
}

/// The program recognises a socket that is not ready by its code.
#[test]
fn a_full_socket_is_reported_with_its_code() {
    let client = client(ARENA);
    let (mut session, socket, _peer) = connected(&client, server(&rustls::version::TLS13, 0));
    let data = pattern(FRAGMENT);
    let error = loop {
        if let Err(error) = session.write(socket.as_raw_fd(), &data) {
            break error;
        }
    };
    assert!(matches!(error, Fault::Io(error) if error.raw_os_error() == Some(libc::EAGAIN)));
}
