//! `std.actor.pubsub`: shards and clients on one stage.
mod support;

/// The stage runs only while the program waits, so which mailbox is full is
/// decided by the order of its sends and not by timing.
#[test]
fn topics_reach_subscribers_through_crowding_restarts_and_limits() {
    let output = support::run_file(include_str!("fixtures/actor_pubsub/stage.plenty"));
    let output = support::assert_success(output);
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        "\
-- order, exclusion, two subscriptions, unsubscribing
a 0 heard 2
a 0 heard 4
a 1 heard 1
a 1 heard 2
b 0 heard 1
b 0 heard 2
b 0 heard 4
(1, 2, 0)
-- a subscriber that has gone
a Seen.Heard(0, 5)
(1, 1, 0)
-- closing while the shard has no room
known at first True
a Seen.Closed
(0, 0, 0)
-- one full subscriber
quick Seen.Heard(0, 1)
quick Seen.Heard(0, 2)
quick Seen.Heard(0, 3)
quick Seen.Heard(0, 4)
quick Seen.Heard(0, 5)
lost some True accounted True True
-- publishing to a full shard
speaker Seen.Unsaid(7)
quick Seen.Heard(0, 8)
-- subscribing to a full shard
speaker Seen.Joined(0)
-- a shard that restarts
a 0 heard 1
topics 3 subscriptions 4
a gaps 4 joined 2
b gaps 2 joined 2
-- limits
a Seen.Invalid
a Seen.Invalid
a Seen.Joined(0)
a Seen.Joined(1)
a Seen.Refused(2)
a Seen.Refused(3)
a Seen.Invalid
a Seen.Invalid
b Seen.Joined(0)
b Seen.Refused(1)
(2, 3, 0)
c Seen.Joined(0)
c Seen.TooMany
-- many topics over several shards
matched 300 shards used 3
"
    );
}
