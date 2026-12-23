import sys

from meter import Board

print(Board(sys.argv[1]).temperature(int(sys.argv[2])))
