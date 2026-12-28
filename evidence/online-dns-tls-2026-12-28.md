# Online DNS/TLS evidence — 2026-12-28 UTC

This snapshot is **observational**, not an ownership or payment assertion. The DNS Inspector used one resolver; TLS Inspector checked port 443 without revocation checking. The evidence was obtained online in this session and transcribed here for reproducible engineering design.

## Observed domain relationships

| Source | Timestamp UTC | Observation | Classification |
|---|---|---|---|
| DNS Inspector: cyber.gov.il | 10:44:29 | A 147.237.2.229 | Observed resolution |
| DNS Inspector: cyber.gov.il | 10:44:29 | MX 10 incd.in.tmes.trendmicro.eu | Observed mail route |
| DNS Inspector: cyber.gov.il | 10:44:29 | NS eur2.akam.net; asia3.akam.net; ns1-69.akam.net; dns3.gov.il; usw2.akam.net; eur6.akam.net; ns1-111.akam.net; use4.akam.net; asia4.akam.net | Observed delegation |
| DNS Inspector: cyber.gov.il | 10:44:29 | SOA blue-egov-grid-master-active.gov.il; hostmaster.tehila.gov.il; serial 2436 | Observed zone metadata |
| DNS Inspector: cyber.gov.il | 10:44:29 | SPF: v=spf1 ip4:147.237.70.203 ip4:147.237.70.204 ip4:147.237.70.205 ip4:147.237.70.206 ip4:192.116.34.105 include:inforumail.com include:spf.tmes.trendmicro.eu -all | Observed policy, not tested delivery |
| DNS Inspector: _dmarc.cyber.gov.il | 10:44:41 | v=DMARC1; p=quarantine; sp=quarantine; fo=1; ri=43200; rua=mailto:dmarc@cyber.gov.il; ruf=mailto:dmarc@cyber.gov.il | Observed policy, not enforcement test |
| DNS Inspector: www.gov.il | 10:44:31 | A 94.188.230.98 | Observed resolution |

## TLS identity observations

| Domain | Timestamp UTC | Valid chain | Leaf SHA-256 | Issuer | Expiry |
|---|---|---|---|---|---|
| cyber.gov.il | 10:44:39 | true | 00B9DB79B23395BD082ECE6E51292F9DC8352F02B0ECF1EDF136F17FA487001A | Sectigo Public Server Authentication CA OV R36 | 2027-02-20 |
| www.gov.il | 10:44:38 | true | 74BAB58090AB0F937318551AB8144F7DF10CA2D51B159F1D2573EAA2F85687A3 | Sectigo Public Server Authentication CA OV R36 | 2027-07-04 |

Both negotiated TLSv1.3 / TLS_AES_256_GCM_SHA384. Neither had revocation checked. The same issuing intermediate does not prove common ownership.

## General-purpose engineering requirements

| Evidence | Insight | Intended benefit | Design | Acceptance |
|---|---|---|---|---|
| DNS record sets | Domain relationships change over time | Historical correlation without overwriting evidence | Observation with timestamp, record type, source and value | Distinct observations preserved |
| MX and SPF | Email routing and authorised senders differ | Avoid conflating mail routes with senders | Typed MX/SPF relationships | Preserve SPF mechanisms, do not infer payment |
| DMARC | Policy is published separately | Enrich mail-security evidence | DMARC parser and source-linked policy edge | Preserve p/sp/rua/ruf without asserting enforcement |
| TLS certificates | Cert fingerprints identify a certificate, not a host owner | Safe infrastructure correlation | Certificate fingerprint and SAN edges | Multiple hosts can share issuer without merged ownership |
| Sitemap URL references | URL advertisements are not proof of content | Reliable cross-source pivots | Link sitemap candidates to separately acquired DNS/TLS observations | No network fetch without scope checks |

## Limitations
No full sitemap was retrieved in this observation. DNS records may be cached and change. DNS Inspector did not supply DNSSEC, DNS history, authoritative resolver comparison or WHOIS. TLS Inspector did not check revocation. No financial settlement, organisational contract, signed procurement or PGP private-key evidence was obtained.

This document is an **online evidence register and engineering specification**, not a completed implementation of DNS/TLS collectors. Existing Rust code and runtime interfaces remain unchanged.
