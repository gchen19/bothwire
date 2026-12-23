import sys

from regbus import Client

print(Client(sys.argv[1]).read(int(sys.argv[2], 0), int(sys.argv[3], 0)))
