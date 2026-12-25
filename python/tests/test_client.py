#!/usr/bin/env python3
"""Tests for the Python client against a fake session.

Stdlib only; run it directly:

    python3 python/tests/test_client.py -v

It needs Unix sockets, so not Windows. What a real session answers is tested in
bothwire-ui/src-tauri/src/script_server.rs.
"""
import json
import os
import socket
import subprocess
import sys
import tempfile
import threading
import unittest

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

from bothwire import Bothwire, BothwireError, DisconnectedError, TimeoutError  # noqa: E402

GONE = {"ok": False, "error": "No serial connection"}
ABORTED = {"ok": False, "error": "Script aborted", "aborted": True}
TIMEOUT = {"ok": False, "error": "timeout", "cursor": 0, "buffer": "partial"}


class ClientTest(unittest.TestCase):
    def session(self, answers=None, default=None):
        """The address of a session that gives `answers[cmd]`, or else `default`."""
        answers = answers or {}
        default = default or {"ok": True}
        # Short, because a socket address fits in about 100 bytes.
        folder = tempfile.TemporaryDirectory(prefix="bwpy", dir="/tmp")
        self.addCleanup(folder.cleanup)
        path = os.path.join(folder.name, "s")
        listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.addCleanup(listener.close)
        listener.bind(path)
        listener.listen(1)
        self.received = []

        def serve():
            connection, _ = listener.accept()
            with connection, connection.makefile("rw", encoding="utf-8") as stream:
                for line in stream:
                    command = json.loads(line)
                    self.received.append(command)
                    answer = answers.get(command["cmd"], default)
                    if answer is None:
                        return
                    stream.write(json.dumps(answer) + "\n")
                    stream.flush()

        threading.Thread(target=serve, daemon=True).start()
        return path

    def connect(self, answers=None, default=None):
        """A client of such a session."""
        client = Bothwire(self.session(answers, default), name="test")
        self.addCleanup(client.close)
        return client

    def asked(self):
        return [c["cmd"] for c in self.received if c["cmd"] != "client_hello"]

    # Every method that asks the session for something.
    CALLS = {
        "send": lambda s: s.send("AT"),
        "send_hex": lambda s: s.send_hex("41"),
        "send_bytes": lambda s: s.send_bytes(b"A"),
        "send_bytes, none": lambda s: s.send_bytes(b""),
        "wait_for": lambda s: s.wait_for("OK", timeout=1),
        "wait_for_regex": lambda s: s.wait_for_regex("OK", timeout=1),
        "expect": lambda s: s.expect("OK", timeout=1),
        "send_and_expect": lambda s: s.send_and_expect("AT", "OK", timeout=1),
        "assert_response": lambda s: s.assert_response("AT", "OK", timeout=1),
        "get_buffer": lambda s: s.get_buffer(),
        "clear_buffer": lambda s: s.clear_buffer(),
        "send_break": lambda s: s.send_break(),
        "set_dtr": lambda s: s.set_dtr(True),
        "set_rts": lambda s: s.set_rts(True),
        "modem_status": lambda s: s.modem_status(),
        "breakpoint": lambda s: s.breakpoint("here"),
        "log": lambda s: s.log("text"),
        "sleep": lambda s: s.sleep(0),
    }

    def test_every_method_is_in_the_table(self):
        methods = {n for n in vars(Bothwire) if not n.startswith("_")} - {"close"}
        self.assertEqual(methods, set(self.CALLS) - {"send_bytes, none"})

    def test_a_refused_call_raises_the_sessions_message(self):
        # The greeting is refused as well, and connecting works all the same.
        for refusal in (GONE, ABORTED):
            for name, call in self.CALLS.items():
                with self.subTest(name, error=refusal["error"]):
                    client = self.connect(default=refusal)
                    with self.assertRaises(BothwireError) as caught:
                        call(client)
                    self.assertIs(type(caught.exception), BothwireError)
                    self.assertEqual(str(caught.exception), refusal["error"])

    def test_a_refusal_without_a_message_is_an_error(self):
        client = self.connect({"send": {"ok": False}})
        with self.assertRaisesRegex(BothwireError, "refused"):
            client.send("AT")

    def test_nothing_is_sent_after_a_refusal(self):
        client = self.connect({"send": GONE})
        with self.assertRaises(BothwireError):
            client.send_and_expect("AT", "OK")
        self.assertEqual(self.asked(), ["get_buffer", "send"])

    def test_a_wait_that_runs_out_raises_timeout_error_with_the_buffer(self):
        answers = {"wait_for": TIMEOUT, "wait_for_regex": TIMEOUT}
        for name in ("wait_for", "wait_for_regex", "expect", "send_and_expect", "assert_response"):
            with self.subTest(name):
                client = self.connect(answers)
                with self.assertRaisesRegex(TimeoutError, "'OK' after 1s") as caught:
                    self.CALLS[name](client)
                self.assertEqual(caught.exception.buffer, "partial")

    def test_answers_are_returned(self):
        client = self.connect({
            "wait_for": {"ok": True, "match": "OK", "buffer": "AT OK"},
            "wait_for_regex": {"ok": True, "match": "OK", "buffer": "AT OK"},
            "get_buffer": {"ok": True, "buffer": ""},
            "modem_status": {"ok": True, "cts": True, "dsr": False, "dcd": False, "ri": True},
        })
        self.assertEqual(client.wait_for("OK"), "AT OK")
        self.assertEqual(client.wait_for_regex("OK"), ("OK", "AT OK"))
        self.assertEqual(client.get_buffer(), "")
        self.assertEqual(
            client.modem_status(), {"cts": True, "dsr": False, "dcd": False, "ri": True}
        )

    def test_no_bytes_are_not_a_mistake(self):
        client = self.connect({"send_hex": {"ok": False, "error": "Invalid hex data"}})
        client.send_bytes(b"")

    def test_breakpoint_works_in_a_session_that_does_not_know_ping(self):
        client = self.connect({"ping": {"ok": False, "error": "Unknown command: ping"}})
        client.breakpoint("here")
        self.assertEqual(self.asked(), ["ping", "breakpoint"])

    def test_leaving_the_with_block_does_not_raise(self):
        with self.connect(default=GONE):
            pass

    def test_a_closed_session_raises_disconnected_error(self):
        client = self.connect({"send": None})
        with self.assertRaises(DisconnectedError):
            client.send("AT")

    def test_the_modem_example_goes_on_without_modem_lines(self):
        # As on a virtual port. That step only shows the lines.
        path = self.session(
            {"modem_status": {"ok": False, "error": "CTS error: Not a typewriter"}},
            default={"ok": True, "match": "OK", "buffer": "OK"},
        )
        python = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
        result = subprocess.run(
            [sys.executable, os.path.join(python, "examples", "at_modem_test.py")],
            env={**os.environ, "BOTHWIRE_SOCKET": path, "PYTHONPATH": python},
            stderr=subprocess.PIPE,
            universal_newlines=True,
            timeout=30,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.received[-1]["message"], "=== All tests passed ===")


if __name__ == "__main__":
    unittest.main()
