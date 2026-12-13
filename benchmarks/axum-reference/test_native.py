"""Run with python3 -B -m unittest test_native from this directory."""

import struct
import unittest

from native import socket_phases


def trace(times, kinds=range(4)):
    events = [(ns << 3) | kinds[i % 4] for i, ns in enumerate(times)]
    return struct.pack(f"=II{len(events)}Q", 0, len(events), *events)


class SocketPhases(unittest.TestCase):
    def test_only_complete_intervals(self):
        log = trace([100, 102, 106, 112, 120, 124, 130, 138])
        self.assertEqual(
            socket_phases(log, 2)[0], {"receive": 3, "received_to_send": 5, "send": 7, "sent_to_receive": 8}
        )

    def test_counts_only_waits_between_send_and_receive(self):
        log = bytearray(trace(range(12)))
        for index in (0, 2, 4):
            log[8 + 8 * index] |= 4
        _, gaps = socket_phases(log, 3)
        self.assertEqual(gaps["with_epoll_wait"], {"count": 1, "total_ns": 1})
        self.assertEqual(gaps["without_epoll_wait"], {"count": 1, "total_ns": 1})

    def test_rejects_missing_extra_and_interleaved_calls(self):
        for log in (
            trace(range(7)),
            trace(range(9)),
            trace(range(8), [0, 0, 1, 1]),
            trace([0, 2, 1, 3, 4, 5, 6, 7]),
        ):
            with self.subTest(log=log), self.assertRaises(RuntimeError):
                socket_phases(log, 2)
