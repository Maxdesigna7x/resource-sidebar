"""Exercise the installed launch protocol without modifying the GNOME session."""
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]


class MonitorTest(unittest.TestCase):
    def test_two_frames(self):
        with tempfile.TemporaryDirectory() as folder:
            target = Path(folder)
            subprocess.run(['cargo', 'build', '--locked', '--manifest-path',
                            str(ROOT / 'monitor/Cargo.toml'), '--target-dir', folder], check=True)
            launcher = target / 'debug/collector.py'
            shutil.copy(ROOT / 'resource-sidebar@randy.local/collector.py', launcher)
            output = subprocess.check_output(['/usr/bin/python3', launcher, '--samples', '2'],
                                             timeout=15, text=True)
            first, second = map(json.loads, output.splitlines())
            self.assertIsNone(first['cpu']['usage'])
            self.assertGreater(second['timestamp'], first['timestamp'])
            self.assertTrue(0 <= second['cpu']['usage'] <= 100)
            self.assertTrue(0 <= second['memory']['used'] <= second['memory']['total'])
            self.assertTrue({'identity','name','integrated','temperature','usage','used_mib','total_mib','frequency_mhz'} <= second['gpu'].keys())
            self.assertIsInstance(second['gpu']['integrated'], bool)
            self.assertEqual(set(second['disk']), {'devices','read','write'})
            self.assertEqual(set(second['network']), {'wifi','interface','down','up'})
