from __future__ import annotations

import unittest
from pathlib import Path
from unittest.mock import MagicMock, patch

from playstation_studio.ps4_manager import host_hub


class TestElevatedProcessHelpers(unittest.TestCase):
    def test_safe_kill_uses_process_name_not_wrapper_arguments(self) -> None:
        script_path = "/tmp/local_dns_server.py"

        command = host_hub._safe_kill_stale(script_path)

        self.assertIn("-o ucomm=", command)
        self.assertNotIn("-o args=", command)
        self.assertIn("[Pp]ython*", command)

    def test_safe_kill_matches_basename_so_other_copies_are_reclaimed(self) -> None:
        """A stale process started from a different copy of the same script
        must still be matched, so pgrep uses the basename not the full path.
        """
        command = host_hub._safe_kill_stale("/opt/bundled/local_dns_server.py")

        self.assertIn("pgrep -f local_dns_server.py", command)
        self.assertNotIn("/opt/bundled/", command)

    def test_udp_ports_are_extracted_from_job_commands(self) -> None:
        jobs = [
            ("dns", "python3 dns.py --records records.json --port 53", Path("/tmp"), Path("/tmp/dns.log")),
            ("autoloader", "python3 host.py --no-dns", Path("/tmp"), Path("/tmp/host.log")),
        ]

        self.assertEqual(host_hub._extract_udp_ports(jobs), {53})

    @patch.object(host_hub.sys, "platform", "darwin")
    @patch.object(host_hub.subprocess, "run")
    def test_batch_kills_stale_script_before_reclaiming_port(self, run_mock: MagicMock) -> None:
        run_mock.return_value.returncode = 0
        run_mock.return_value.stdout = "dns=123\n"
        run_mock.return_value.stderr = ""
        script_path = Path(__file__)
        jobs = [
            (
                "dns",
                f"python3 {script_path} --port 53",
                script_path.parent,
                Path("/tmp/dns.log"),
            )
        ]

        ok, _message, _processes = host_hub.run_elevated_batch(jobs)

        self.assertTrue(ok)
        shell_script = run_mock.call_args.args[0][2]
        self.assertLess(shell_script.index("pgrep -f"), shell_script.index("lsof -tiUDP:53"))


if __name__ == "__main__":
    unittest.main()
