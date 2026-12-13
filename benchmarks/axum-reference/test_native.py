"""Run with python3 -B -m unittest test_native from this directory."""

import struct
import unittest

from native import socket_phases


def trace(times, kinds=range(4)):
    events = [(ns << 2) | kinds[i % 4] for i, ns in enumerate(times)]
    return struct.pack(f"=II{len(events)}Q", 0, len(events), *events)


class SocketPhases(unittest.TestCase):
    def test_only_complete_intervals(self):
        log = trace([100, 102, 106, 112, 120, 124, 130, 138])
        self.assertEqual(
            socket_phases(log, 2), {"receive": 3, "received_to_send": 5, "send": 7, "sent_to_receive": 8}
        )

    def test_rejects_missing_extra_and_interleaved_calls(self):
        for log in (
            trace(range(7)),
            trace(range(9)),
            trace(range(8), [0, 0, 1, 1]),
            trace([0, 2, 1, 3, 4, 5, 6, 7]),
        ):
            with self.subTest(log=log), self.assertRaises(RuntimeError):
                socket_phases(log, 2)
