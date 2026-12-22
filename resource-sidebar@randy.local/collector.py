#!/usr/bin/python3
"""Compatibility entry point for GNOME Shell's existing extension."""
import os
import sys
exe = os.path.join(os.path.dirname(os.path.abspath(__file__)), "randy-monitor")
os.execv(exe, [exe, *(sys.argv[1:] or ["--share"])])
