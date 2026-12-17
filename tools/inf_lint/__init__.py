"""Offline Windows INF lint package for the nvdriver-windows WDDM package.

Zero third-party dependencies (Python 3 standard library only). Every
rule cites public Microsoft Learn pages (citation-only facts):

- ``version`` — ``[Version]`` completeness and values:
  https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-version-section
  https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-driverver-directive
- ``decoration`` — Manufacturer/Models ``TargetOSVersion`` decorations:
  https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-manufacturer-section
  https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-models-section
  https://learn.microsoft.com/en-us/windows-hardware/drivers/install/combining-platform-extensions-with-operating-system-versions
- ``run_from_store`` — DIRID 13 subdir/rename/DelFiles/RenFiles/ServiceBinary:
  https://learn.microsoft.com/en-us/windows-hardware/drivers/develop/run-from-driver-store
  https://learn.microsoft.com/en-us/windows-hardware/drivers/install/using-dirids
- ``section_references`` — directive/string/copy/model/service references:
  https://learn.microsoft.com/en-us/windows-hardware/drivers/install/general-syntax-rules-for-inf-files
  https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-strings-section
  https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/inf-validation-errors-and-warnings
- ``source_disks`` — SourceDisksNames/SourceDisksFiles syntax and disk IDs:
  https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-sourcedisksnames-section
  https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-sourcedisksfiles-section
- ``wrong_inf_style`` — offline ERROR_WRONG_INF_STYLE triggers:
  https://learn.microsoft.com/en-us/windows/win32/setupapi/error-codes--setup-api-
  https://learn.microsoft.com/en-us/windows/win32/api/setupapi/nf-setupapi-setupopenappendinfilew
  https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/inf-validation-errors-and-warnings
  https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-defaultinstall-section

Static lint is ``[A]`` evidence only; guest acceptance still requires
``infverif`` on the exact packaged INF and ``setupapi.dev.log`` capture.
"""

from .config import CHECK_DESCRIPTIONS, CHECK_ORDER, RULE_CITATIONS
from .parser import parse_inf
from .report import main, validate_inf, validate_text

__all__ = [
    "CHECK_DESCRIPTIONS",
    "CHECK_ORDER",
    "RULE_CITATIONS",
    "main",
    "parse_inf",
    "validate_inf",
    "validate_text",
]
