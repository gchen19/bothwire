import unittest

from telemetry.frames import Decoder


class DecoderTest(unittest.TestCase):
    def test_one_record(self):
        self.assertEqual(Decoder().feed(bytes.fromhex("7e010001000a272d7e")), [(1, bytes.fromhex("0001000a"))])


if __name__ == "__main__":
    unittest.main()
