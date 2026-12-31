#!/usr/bin/env python3
"""Validate public GEOINT health-check targets and pin them to public IPs."""
from __future__ import annotations

import csv
import ipaddress
import json
import re
import socket
import sys
from pathlib import Path
from urllib.parse import urlsplit

ALLOWED_HOSTS = frozenset(
    {
        "data.gov.au",
        "data.gnss.ga.gov.au",
        "metadata.gnss.ga.gov.au",
        "ecat.ga.gov.au",
        "explorer.dea.ga.gov.au",
        "linkeddata.pid.geoscience.gov.au",
        "elevation.fsdf.org.au",
        "geo.abs.gov.au",
        "geology.information.qld.gov.au",
        "ows.dea.ga.gov.au",
        "qldglobe.information.qld.gov.au",
        "qldspatial.information.qld.gov.au",
        "services.ga.gov.au",
        "spatial-gis.information.qld.gov.au",
        "spatial-img.information.qld.gov.au",
        "www.ga.gov.au",
    }
)
HEALTHCHECK_KINDS = frozenset({"arcgis-json", "arcgis-directory-json", "ogc-xml", "ckan-json", "stac-json", "ogc-api-json", "geonetwork-json", "gnss-json"})


def validate_https_url(value: str, label: str) -> str:
    if not isinstance(value, str) or not value or any(ch.isspace() for ch in value):
        raise ValueError(f"{label}: missing URL or whitespace")
    try:
        parsed = urlsplit(value)
        port = parsed.port
    except ValueError as error:
        raise ValueError(f"{label}: malformed URL") from error
    host = (parsed.hostname or "").lower()
    if (
        parsed.scheme != "https"
        or not host
        or host not in ALLOWED_HOSTS
        or parsed.username is not None
        or parsed.password is not None
        or port not in (None, 443)
        or parsed.fragment
    ):
        raise ValueError(f"{label}: URL violates HTTPS/public-host policy")
    return host


def resolve_public_ips(host: str) -> tuple[str, ...]:
    try:
        records = socket.getaddrinfo(host, 443, type=socket.SOCK_STREAM)
    except OSError as error:
        raise ValueError(f"{host}: DNS resolution failed") from error
    addresses = {
        ipaddress.ip_address(record[4][0].split("%", 1)[0])
        for record in records
    }
    if not addresses:
        raise ValueError(f"{host}: DNS returned no addresses")
    if any(not address.is_global for address in addresses):
        raise ValueError(f"{host}: DNS returned a non-public address")
    return tuple(sorted(address.compressed for address in addresses))


def validate_registry(path: Path, resolver=None):
    if resolver is None:
        resolver = resolve_public_ips
    try:
        config = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        raise ValueError(f"cannot read endpoint registry: {error}") from error

    if not isinstance(config, dict):
        raise ValueError("endpoint registry root must be an object")

    policy = config.get("policy")
    required_policy = {
        "public_only": True,
        "allow_private_network_targets": False,
        "allow_credentials": False,
        "allow_person_tracking": False,
        "automatic_downloads": False,
        "verify_tls": True,
    }
    if not isinstance(policy, dict) or any(
        policy.get(key) is not expected for key, expected in required_policy.items()
    ):
        raise ValueError("endpoint registry violates required safety policy")

    if config.get("schema_version") != 1:
        raise ValueError("unsupported endpoint registry schema")
    timeout = config.get("default_timeout_seconds")
    connect_timeout = config.get("connect_timeout_seconds")
    concurrency = config.get("max_concurrent_probes")
    if type(timeout) is not int or not 1 <= timeout <= 60:
        raise ValueError("default timeout must be between 1 and 60 seconds")
    if type(connect_timeout) is not int or not 1 <= connect_timeout <= 15:
        raise ValueError("connect timeout must be between 1 and 15 seconds")
    if type(concurrency) is not int or not 1 <= concurrency <= 8:
        raise ValueError("max concurrency must be between 1 and 8")

    endpoints = config.get("endpoints")
    if not isinstance(endpoints, list) or not 1 <= len(endpoints) <= 128:
        raise ValueError("endpoint list must contain 1..128 entries")

    seen: set[str] = set()
    probes = []
    for endpoint in endpoints:
        if not isinstance(endpoint, dict):
            raise ValueError("endpoint entry must be an object")
        identifier = endpoint.get("id")
        if (
            not isinstance(identifier, str)
            or not re.fullmatch(r"[a-z0-9][a-z0-9-]{0,63}", identifier)
            or identifier in seen
        ):
            raise ValueError("endpoint identifier is invalid or duplicated")
        seen.add(identifier)

        url_host = validate_https_url(endpoint.get("url"), f"{identifier}.url")
        if endpoint.get("auth") != "none":
            raise ValueError(f"{identifier}: credentials/authentication are disallowed")

        enabled = endpoint.get("enabled")
        if not isinstance(enabled, bool):
            raise ValueError(f"{identifier}: enabled must be boolean")
        probe_url = endpoint.get("healthcheck_url")
        if enabled and not isinstance(probe_url, str):
            raise ValueError(f"{identifier}: enabled endpoint lacks healthcheck_url")
        if probe_url is None:
            continue

        probe_host = validate_https_url(probe_url, f"{identifier}.healthcheck_url")
        if probe_host != url_host:
            raise ValueError(f"{identifier}: healthcheck host differs from source host")
        kind = endpoint.get("healthcheck_kind")
        if kind not in HEALTHCHECK_KINDS:
            raise ValueError(f"{identifier}: unsupported health-check kind")
        if enabled:
            ips = resolver(probe_host)
            probes.append(
                (
                    identifier,
                    str(endpoint.get("protocol", "")),
                    endpoint["url"],
                    probe_url,
                    kind,
                    probe_host,
                    ",".join(ips),
                )
            )

    if not probes:
        raise ValueError("no enabled public health-check endpoints")
    return config, probes


def main() -> int:
    if len(sys.argv) != 3:
        print(
            f"usage: {Path(sys.argv[0]).name} <registry.json> <output.tsv>",
            file=sys.stderr,
        )
        return 64
    try:
        config, probes = validate_registry(Path(sys.argv[1]))
        with Path(sys.argv[2]).open("w", encoding="utf-8", newline="") as stream:
            writer = csv.writer(stream, delimiter="\t", lineterminator="\n")
            writer.writerows(probes)
        print(
            f"GEOINT_PREFLIGHT_PASS endpoints={len(probes)} "
            f"hosts={len({row[5] for row in probes})} "
            f"max_concurrent={config['max_concurrent_probes']}"
        )
        return 0
    except (ValueError, OSError) as error:
        print(f"GEOINT_PREFLIGHT_FAIL: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
