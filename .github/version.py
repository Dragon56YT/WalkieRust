"""Elige la versión de la release y la escribe en Cargo.toml y Cargo.lock.

Si VERSION está vacía, suma 1 al último número de la versión más alta que
exista (etiquetas o Cargo.toml). Si no, usa la pedida, que debe ser mayor.
"""
import os
import re
import subprocess
import sys

PATTERN = re.compile(r"^v?(\d+)\.(\d+)\.(\d+)(?:-([a-z]+)(\d+))?$")


def key(version):
    m = PATTERN.match(version)
    if not m:
        return None
    a, b, c, pre, n = m.groups()
    return (int(a), int(b), int(c), pre is None, pre or "", int(n or 0))


def following(version):
    a, b, c, stable, pre, n = key(version)
    return f"{a}.{b}.{c + 1}" if stable else f"{a}.{b}.{c}-{pre}{n + 1}"


def choose(wanted, current, tags):
    released = [t for t in tags if key(t)]
    top = max(released, key=key, default=None)
    wanted = wanted.strip().lstrip("v")
    if wanted:
        if not key(wanted):
            sys.exit(f"::error::Versión no válida: {wanted} (ejemplos: 0.13.0 o 0.13.0-beta1)")
        if top and key(wanted) <= key(top):
            sys.exit(f"::error::{wanted} no es mayor que la última publicada ({top})")
        return wanted
    # Cargo.toml manda si va por delante de todo lo publicado.
    if not top or key(current) > key(top):
        return current
    return following(top.lstrip("v"))


def main():
    cargo = open("Cargo.toml", encoding="utf-8").read()
    current = re.search(r'(?m)^version\s*=\s*"([^"]+)"', cargo).group(1)
    refs = subprocess.run(["git", "ls-remote", "--tags", "origin"],
                          capture_output=True, text=True, check=True).stdout
    tags = [line.split("refs/tags/")[1] for line in refs.splitlines() if not line.endswith("^{}")]
    new = choose(os.environ.get("VERSION", ""), current, tags)
    for path, before in (("Cargo.toml", '(?m)^(version\\s*=\\s*)"[^"]+"'),
                         ("Cargo.lock", '(name = "walkierust"\\nversion = )"[^"]+"')):
        text = open(path, encoding="utf-8").read()
        text, count = re.subn(before, lambda m: f'{m.group(1)}"{new}"', text, count=1)
        assert count == 1, path
        open(path, "w", encoding="utf-8").write(text)
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as out:
        out.write(f"ver={new}\n")
    print(f"Versión de esta release: {new}")


if __name__ == "__main__":
    main()
