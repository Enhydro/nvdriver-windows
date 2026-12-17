"""Shared constants and MS Learn citations for the offline INF lint."""

from __future__ import annotations

import re
from pathlib import Path

DEFAULT_INF_PATH = Path("packaging/inf/nvdriver_wddm.inf")

REQUIRED_VERSION_KEYS = (
    "Signature",
    "Class",
    "ClassGuid",
    "Provider",
    "DriverVer",
    "CatalogFile",
)

DISPLAY_GUID = "{4d36e968-e325-11ce-bfc1-08002be10318}"
GUID_RE = re.compile(
    r"^\{[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-"
    r"[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\}$"
)
CATALOG_RE = re.compile(r'^[^\\/:*?"<>|]+\.cat$', re.IGNORECASE)
DRIVERVER_DATE_RE = re.compile(r"^(\d{2})[/-](\d{2})[/-](\d{4})$")
DRIVERVER_VERSION_RE = re.compile(r"^(\d+)\.(\d+)\.(\d+)\.(\d+)$")
SERVICE_BINARY_RE = re.compile(r"^%(\d+)%\\([^\\/]+)$", re.IGNORECASE)
ARCHES = {"x86", "ia64", "amd64", "arm", "arm64"}

DIRECTIVE_SECTION_REFS = (
    "addreg",
    "delreg",
    "bitreg",
    "delfiles",
    "renfiles",
    "profileitems",
    "logconfig",
    "updateinis",
    "updateinifields",
    "ini2reg",
    "registerdlls",
    "unregisterdlls",
)

CHECK_ORDER = (
    "version",
    "decoration",
    "run_from_store",
    "section_references",
    "source_disks",
    "wrong_inf_style",
)

CHECK_DESCRIPTIONS = {
    "version": "[Version] completeness and values (Signature/Class/ClassGuid/Provider/DriverVer/CatalogFile)",
    "decoration": "TargetOSVersion decoration syntax and matching Models section",
    "run_from_store": "DIRID 13 subdir/rename/DelFiles/RenFiles/ServiceBinary rules",
    "section_references": "section, string-token, copy-file and service references resolve",
    "source_disks": "SourceDisksNames/SourceDisksFiles syntax and disk IDs",
    "wrong_inf_style": "offline ERROR_WRONG_INF_STYLE triggers (Signature/section/DefaultInstall)",
}

RULE_CITATIONS = {
    "version": [
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-version-section",
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-driverver-directive",
    ],
    "decoration": [
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-manufacturer-section",
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-models-section",
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/install/combining-platform-extensions-with-operating-system-versions",
    ],
    "run_from_store": [
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/develop/run-from-driver-store",
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/install/using-dirids",
    ],
    "section_references": [
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/install/general-syntax-rules-for-inf-files",
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-strings-section",
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/inf-validation-errors-and-warnings",
    ],
    "source_disks": [
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-sourcedisksnames-section",
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-sourcedisksfiles-section",
    ],
    "wrong_inf_style": [
        "https://learn.microsoft.com/en-us/windows/win32/setupapi/error-codes--setup-api-",
        "https://learn.microsoft.com/en-us/windows/win32/api/setupapi/nf-setupapi-setupopenappendinfilew",
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/devtest/inf-validation-errors-and-warnings",
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/install/inf-defaultinstall-section",
    ],
}
