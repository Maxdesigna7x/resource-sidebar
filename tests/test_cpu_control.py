import importlib.machinery
import importlib.util
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

loader = importlib.machinery.SourceFileLoader(
    'cpu_control', str(Path(__file__).resolve().parents[1] / 'cpu-control/resource-sidebar-cpu'))
spec = importlib.util.spec_from_loader(loader.name, loader)
cpu = importlib.util.module_from_spec(spec)
loader.exec_module(cpu)


class CpuControlTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.first = self.make_policy(0, 4300000)
        self.second = self.make_policy(2, 3500000)

    def make_policy(self, index, maximum):
        policy = self.root / f'policy{index}'
        policy.mkdir()
        for name, value in dict(cpuinfo_max_freq=maximum, scaling_max_freq=maximum,
                                scaling_min_freq=800000, scaling_governor='powersave').items():
            (policy / name).write_text(f'{value}\n')
        return policy

    def test_adjusts_all_policies_and_restores_maximum(self):
        self.assertEqual(cpu.apply(self.root, 80), dict(
            percent=80, mixed=False, min_khz=2800000, max_khz=3440000))
        self.assertEqual((self.first / 'scaling_min_freq').read_text(), '800000\n')
        self.assertEqual((self.first / 'scaling_governor').read_text(), 'powersave\n')
        self.assertEqual(cpu.apply(self.root, 100)['percent'], 100)
        self.assertEqual(cpu.read_number(self.first, 'scaling_max_freq'), 4300000)
        self.assertEqual(cpu.read_number(self.second, 'scaling_max_freq'), 3500000)

    def test_rejects_unsupported_limits_before_writing(self):
        (self.second / 'scaling_min_freq').write_text('2900000\n')
        with self.assertRaisesRegex(ValueError, 'policy2'):
            cpu.apply(self.root, 80)
        with self.assertRaisesRegex(ValueError, '50 y 100'):
            cpu.apply(self.root, 49)
        self.assertEqual(cpu.read_number(self.first, 'scaling_max_freq'), 4300000)

    def test_restores_changed_policies_when_later_write_fails(self):
        write_limit = cpu.write_limit

        def write(policy, target):
            if policy == self.second:
                raise OSError('simulated write failure')
            write_limit(policy, target)

        with patch.object(cpu, 'write_limit', side_effect=write):
            with self.assertRaisesRegex(OSError, 'simulated write failure'):
                cpu.apply(self.root, 80)
        self.assertEqual(cpu.status(self.root)['percent'], 100)
        self.assertEqual(cpu.read_number(self.first, 'scaling_max_freq'), 4300000)

    def test_reports_mixed_limits(self):
        cpu.write_limit(self.first, 3440000)
        self.assertTrue(cpu.status(self.root)['mixed'])

    def test_refuses_changes_without_root(self):
        with patch.object(cpu.os, 'geteuid', return_value=1000), patch.object(cpu, 'apply') as apply, \
             patch.object(cpu.sys, 'stderr'):
            self.assertEqual(cpu.main(['apply', '80']), 1)
        apply.assert_not_called()
