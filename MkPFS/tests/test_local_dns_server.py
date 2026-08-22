from __future__ import annotations

import errno
import unittest
from unittest.mock import MagicMock, patch

from playstation_studio.ps4_manager.dns_tools import local_dns_server


class TestLocalDnsServerBinding(unittest.TestCase):
    def test_bind_reclaims_stale_port_and_retries_once(self) -> None:
        first_socket = MagicMock()
        first_socket.bind.side_effect = OSError(errno.EADDRINUSE, "Address already in use")
        second_socket = MagicMock()

        with (
            patch.object(local_dns_server.socket, "socket", side_effect=[first_socket, second_socket]),
            patch.object(local_dns_server, "_reclaim_stale_dns_processes", return_value=True) as reclaim,
        ):
            sock = local_dns_server._bind_udp_socket(53)

        self.assertIs(sock, second_socket)
        first_socket.close.assert_called_once()
        reclaim.assert_called_once_with(53)
        second_socket.bind.assert_called_once_with(("0.0.0.0", 53))


if __name__ == "__main__":
    unittest.main()
