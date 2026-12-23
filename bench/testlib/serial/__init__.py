"""The little of pyserial that the task repositories use, for bench/test_agents.py on a
machine without it. Never used to grade an agent, whose code may need the rest."""
import fcntl
import os
import select
import termios
import time
import tty


class SerialException(IOError):
    pass


class Serial:
    def __init__(self, port, baudrate=9600, timeout=None, exclusive=None):
        self.timeout = timeout
        try:
            self.fd = os.open(port, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
        except OSError as exc:
            raise SerialException(f"could not open port {port}: {exc}") from exc
        if exclusive:
            fcntl.flock(self.fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        tty.setraw(self.fd)
        attrs = termios.tcgetattr(self.fd)
        attrs[4] = attrs[5] = getattr(termios, f"B{baudrate}")
        termios.tcsetattr(self.fd, termios.TCSANOW, attrs)
        self.reset_input_buffer()

    def write(self, data):
        return os.write(self.fd, data)

    def read(self, size=1):
        return self._until(lambda got: len(got) >= size, size)

    def read_until(self, expected=b"\n"):
        return self._until(lambda got: got.endswith(expected), None)

    def _until(self, done, size):
        got, end = b"", None if self.timeout is None else time.monotonic() + self.timeout
        while not done(got):
            left = None if end is None else max(0, end - time.monotonic())
            if not select.select([self.fd], [], [], left)[0]:
                break
            got += os.read(self.fd, 1 if size is None else size - len(got))
        return got

    def reset_input_buffer(self):
        termios.tcflush(self.fd, termios.TCIFLUSH)

    def close(self):
        if self.fd is not None:
            os.close(self.fd)
            self.fd = None

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()
