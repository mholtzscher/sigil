"""Reject renderer dependencies on plugin packages, including new plugins."""

import re
from pathlib import Path


root = Path(__file__).resolve().parents[1]
plugins = root / "plugins"
shell = root / "shell"
packages = set()
for manifest in plugins.rglob("package.blood"):
    match = re.search(r'\bname:\s*"([^"]+)"', manifest.read_text())
    if not match:
        raise SystemExit(f"Missing package name: {manifest}")
    packages.add(match[1])

if not packages:
    raise SystemExit("No plugin packages found")

# Blood checks code references. Also reject unused dependency grants and
# indirect access to the runtime's instance and frame storage.
deps = set(re.findall(r'\bname:\s*"([^"]+)"', (shell / "package.blood").read_text()))
if forbidden := sorted(deps & packages):
    raise SystemExit(f"shell depends on plugin packages: {', '.join(forbidden)}")

for path in shell.rglob("*.blood"):
    for number, line in enumerate(path.read_text().splitlines(), 1):
        if re.search(r"\.(plugins|plugin_view)\b", line.partition("//")[0]):
            raise SystemExit(f"{path}:{number}: expose a runtime projection instead")

print(f"shell boundary OK ({len(packages)} plugin packages)")
