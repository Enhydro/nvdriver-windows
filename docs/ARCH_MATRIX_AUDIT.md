# GPU Architecture Matrix Audit

Static audit by `tools/audit_arch_matrix.py`. Evidence tags: `[A]` static mechanical audit; `[V]` offline test verification. Not a runtime claim about live silicon behavior per architecture.

Result: **PASS**

| Check | Status | Detail |
|---|---|---|
| `arch_families_mapped` | PASS | 11/11 families present and boot42-mapped |
| `arch_mmu_and_boot_paths` | PASS | MMU formats and Pre-GSP/GSP-RM predicates match expected matrix |
| `pci_ids_match_inf` | PASS | src=95 inf=95 matched=95 missing_from_inf=[] extra_in_inf=[] |
| `parity_doc_arch_codes` | PASS | all 11 arch codes documented in PARITY_AND_UNLOCKS.md |

## Architecture Matrix

| Family | Code | MMU | Boot path | Pre-GSP | GSP required | Mapped |
|---|---|---|---|---|---|---|
| `Maxwell1` | `0x11` | Ver1 | Pre-GSP | yes | no | yes |
| `Maxwell2` | `0x12` | Ver1 | Pre-GSP | yes | no | yes |
| `Pascal` | `0x13` | Ver2 | Pre-GSP | yes | no | yes |
| `Volta` | `0x14` | Ver2 | Pre-GSP | yes | no | yes |
| `Turing` | `0x16` | Ver2 | Dual-capable | no | no | yes |
| `Ampere` | `0x17` | Ver2 | Dual-capable | no | no | yes |
| `Hopper` | `0x18` | Ver3 | GSP-RM required | no | yes | yes |
| `Ada` | `0x19` | Ver2 | Dual-capable | no | no | yes |
| `Blackwell1` | `0x1a` | Ver3 | GSP-RM required | no | yes | yes |
| `Blackwell2` | `0x1b` | Ver3 | GSP-RM required | no | yes | yes |
| `Rubin` | `0x1c` | Ver3 | GSP-RM required | no | yes | yes |

PCI parity: src=95 inf=95 matched=95 missing_from_inf=0 extra_in_inf=0

