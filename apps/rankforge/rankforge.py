#!/usr/bin/env python3
"""rankforge entry point — see rf/cli.py."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from rf.cli import main

if __name__ == "__main__":
    main(sys.argv[1:])
