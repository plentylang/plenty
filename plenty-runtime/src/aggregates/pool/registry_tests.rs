use super::*;
use std::os::unix::net::UnixStream;

fn acquire(pool: u64, ticket: &mut u64) -> Attempt {
    let mut spare = Some(event().unwrap());
    let mut after = After::default();
    let attempt = with(pool, |state| {
        state.acquire(ticket, 0, false, &mut spare, &mut after)
    });
    after.settle();
    attempt.unwrap()
}

/// Lent and waiting borrowers, and idle connections.
fn counts(pool: u64) -> [i64; 3] {
    with(pool, |state| [3, 5, 4].map(|which| state.number(which))).unwrap()
}

/// The moment between a grant and the waiter's next attempt is too short for
/// a program to leave in it reliably.
#[test]
fn a_waiter_that_leaves_after_a_grant_passes_the_connection_on() {
    let limits = Limits {
        connections: 1,
        side: 0,
        waiters: 2,
        state: 0,
        idle: Duration::from_secs(60),
    };
    let (pool, _) = open(b"localhost", b"", 1, limits).unwrap().unwrap();
    let (mut lender, mut first, mut second) = (0, 0, 0);
    let Attempt::Place(index, None) = acquire(pool, &mut lender) else {
        panic!("an empty pool lends a place without a connection");
    };
    let (socket, _peer) = UnixStream::pair().unwrap();
    let fd = socket.as_raw_fd();
    let installed = with(pool, |state| {
        state.install(index, lender, Arc::new(socket.into()))
    });
    assert!(matches!(installed, Some(Ok(None))));
    assert!(matches!(acquire(pool, &mut first), Attempt::Wait(_)));
    assert!(matches!(acquire(pool, &mut second), Attempt::Wait(_)));

    let (after, _) = with(pool, |state| state.release(index, lender, Vec::new())).unwrap();
    after.settle();
    assert_eq!(counts(pool), [1, 1, 0]);

    // The first waiter was granted the connection. The second gets it next.
    with(pool, |state| state.leave(first)).unwrap().settle();
    assert_eq!(counts(pool), [1, 0, 0]);
    let Attempt::Place(_, Some(link)) = acquire(pool, &mut second) else {
        panic!("the second waiter gets the connection");
    };
    assert_eq!(link.fd, fd);

    with(pool, |state| state.abandon(index, second))
        .unwrap()
        .settle();
    assert_eq!(counts(pool), [0, 0, 0]);
    close(pool, true);
}
