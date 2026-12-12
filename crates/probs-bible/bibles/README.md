# Bundled Bible translations

ProBS ships these three public-domain translations (M5-03, ADR-019). No
licensed text may be added here: licensed translations (HSV, NBV21, …) are
imported by the church on its own Mac.

Each `.tsv` file was made with ProBS's own importers:

```bash
cargo run --release -p probs-bible --example bundle -- --abbrev SV \
  --name "Statenvertaling" --language nl --version 1 --rights "…" \
  --out crates/probs-bible/bibles/sv.tsv <source file or folder>
```

Verse text only: footnotes, cross-references, headings, psalm titles that are
not part of a verse, and word markup were left out; the words are unchanged.
Raise `--version` when a file is regenerated, so installed copies update.

| File | Translation | Source | SHA-256 of the source | Licence |
|---|---|---|---|---|
| `sv.tsv` | Statenvertaling (1637), the spelling of the 19th-century editions | `dut-statenvertaling.zefania.xml` from [open-bibles](https://github.com/seven1m/open-bibles) at commit `bfee1dc` (Zefania XML, originally from the Zefania project) | `d2d2359a88179e308103b9cfca8b9cce101fcc321747700baa494672a562e752` | Public domain |
| `kjv.tsv` | King James Version (1769 standard text) | [eBible.org `eng-kjv2006`](https://ebible.org/Scriptures/details.php?id=eng-kjv2006), `eng-kjv2006_usfm.zip`, downloaded 2026-12-13 | `78f16ccdd16a03866285e103a0bb147480efaab6466d345e6de26a6cf0486d92` | Public domain, except in the United Kingdom (Crown letters patent) |
| `web.tsv` | World English Bible | [eBible.org `engwebp`](https://ebible.org/Scriptures/details.php?id=engwebp), `engwebp_usfm.zip`, downloaded 2026-12-13 | `97241a139e4ef0f0e8e544b28eb56e2cf2f3ccfdb7f40856851eb333e5065c1a` | Public domain; "World English Bible" is a trademark of eBible.org, usable for the unchanged text |

Counts: SV 66 books, 31,080 verses; KJV 66 books, 31,102 verses; WEB 66
books, 31,098 verses.
