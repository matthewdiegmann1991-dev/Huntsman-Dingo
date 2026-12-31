from __future__ import annotations

import importlib.util
import json
import socket
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

validator_path = Path(__file__).resolve().parents[1] / "scripts" / "validate-geoint-endpoints.py"
spec = importlib.util.spec_from_file_location("validate_geoint_endpoints", validator_path)
if spec is None or spec.loader is None:
    raise RuntimeError("could not load GEOINT endpoint validator")
target = importlib.util.module_from_spec(spec)
spec.loader.exec_module(target)


class GeoIntEndpointPolicyTests(unittest.TestCase):
    def test_accepts_only_allowlisted_https_authorities(self):
        self.assertEqual(
            target.validate_https_url(
                "https://geo.abs.gov.au/arcgis/rest/services/ASGS2026/AUS/MapServer",
                "test",
            ),
            "geo.abs.gov.au",
        )

    def test_rejects_http_credentials_private_hosts_ports_and_fragments(self):
        invalid = [
            "http://geo.abs.gov.au/service",
            "https://user:password@geo.abs.gov.au/service",
            "https://127.0.0.1/service",
            "https://geo.abs.gov.au:8443/service",
            "https://geo.abs.gov.au/service#fragment",
        ]
        for value in invalid:
            with self.subTest(value=value):
                with self.assertRaises(ValueError):
                    target.validate_https_url(value, "test")

    def test_rejects_private_dns_answers(self):
        records = [
            (socket.AF_INET, socket.SOCK_STREAM, 6, "", ("10.0.0.5", 443))
        ]
        with patch.object(target.socket, "getaddrinfo", return_value=records):
            with self.assertRaisesRegex(ValueError, "non-public"):
                target.resolve_public_ips("geo.abs.gov.au")

    def test_returns_only_public_pinned_addresses(self):
        records = [
            (socket.AF_INET, socket.SOCK_STREAM, 6, "", ("1.1.1.1", 443))
        ]
        with patch.object(target.socket, "getaddrinfo", return_value=records):
            self.assertEqual(
                target.resolve_public_ips("geo.abs.gov.au"),
                ("1.1.1.1",),
            )

    def test_checked_in_registry_passes_policy_with_pinned_test_dns(self):
        registry = (
            Path(__file__).resolve().parents[1]
            / "config"
            / "geoint"
            / "endpoints.json"
        )
        with patch.object(target, "resolve_public_ips", return_value=("1.1.1.1",)):
            config, probes = target.validate_registry(registry)
        expected = sum(
            1 for endpoint in config["endpoints"]
            if endpoint["enabled"] and endpoint.get("healthcheck_url")
        )
        self.assertEqual(len(probes), expected)
        self.assertGreaterEqual(expected, 50)
        self.assertTrue(all(row[5] in target.ALLOWED_HOSTS for row in probes))

    def test_probe_script_pins_public_targets_and_bounds_responses(self):
        script = (
            Path(__file__).resolve().parents[1]
            / "scripts"
            / "verify-geoint-endpoints.sh"
        ).read_text(encoding="utf-8")
        self.assertNotIn("--location", script)
        self.assertNotIn("--insecure", script)
        self.assertIn("--resolve", script)
        self.assertIn("--max-filesize 1048576", script)
        self.assertIn("--write-out '%{http_code}\\t%{time_total}\\n' \"$probe\"", script)

    def test_probe_report_stdout_is_machine_readable(self):
        script = (
            Path(__file__).resolve().parents[1]
            / "scripts"
            / "verify-geoint-endpoints.sh"
        ).read_text(encoding="utf-8")
        self.assertIn('python3 "$PREFLIGHT" "$CONFIG" "$tmp/probes.tsv" >&2', script)
        self.assertIn("printf 'id\\tprotocol\\tstatus\\thttp\\tseconds\\turl\\n'", script)
        self.assertIn('HUNTSMAN_GEOINT_REPORT_ONLY:-0', script)
        self.assertIn('(( total > 0 ))', script)

    def test_rejects_non_object_registry_roots(self):
        for root in (None, [], "invalid", 1, True):
            with self.subTest(root=root):
                with tempfile.TemporaryDirectory() as directory:
                    path = Path(directory) / "invalid.json"
                    path.write_text(json.dumps(root), encoding="utf-8")
                    with self.assertRaisesRegex(ValueError, "root must be an object"):
                        target.validate_registry(path, resolver=lambda _: ("1.1.1.1",))

    def test_rejects_boolean_resource_limits(self):
        registry = (
            Path(__file__).resolve().parents[1]
            / "config"
            / "geoint"
            / "endpoints.json"
        )
        original = json.loads(registry.read_text(encoding="utf-8"))
        for key in (
            "default_timeout_seconds",
            "connect_timeout_seconds",
            "max_concurrent_probes",
        ):
            with self.subTest(key=key):
                config = dict(original)
                config[key] = True
                with tempfile.TemporaryDirectory() as directory:
                    path = Path(directory) / "invalid.json"
                    path.write_text(json.dumps(config), encoding="utf-8")
                    with self.assertRaisesRegex(ValueError, "must be between|max concurrency"):
                        target.validate_registry(path, resolver=lambda _: ("1.1.1.1",))

    def test_policy_rejects_private_targets(self):
        registry = (
            Path(__file__).resolve().parents[1]
            / "config"
            / "geoint"
            / "endpoints.json"
        )
        config = json.loads(registry.read_text(encoding="utf-8"))
        config["policy"]["allow_private_network_targets"] = True
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "bad.json"
            path.write_text(json.dumps(config), encoding="utf-8")
            with patch.object(target, "resolve_public_ips", return_value=("1.1.1.1",)):
                with self.assertRaisesRegex(ValueError, "safety policy"):
                    target.validate_registry(path)


if __name__ == "__main__":
    unittest.main()
