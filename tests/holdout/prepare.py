"""Materialize pinned production text, with no Git checkout, build or test execution."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tarfile
import tempfile

PINS = {
    'roller': [('apache/roller', 'ca84e3c2b22d59ca48a3ea4fbd5a7dcf28c79e36', '')],
    'petclinic': [
        ('spring-petclinic/spring-petclinic-angular', '9dad461e1539adc219d75fcaa3842c619ca9951c', 'angular'),
        ('spring-petclinic/spring-petclinic-rest', '476026ae8bc519b197bc70d55f936b3c6449972d', 'rest')
    ]
}
EXTENSIONS = {'.java', '.xml', '.sql', '.properties', '.yaml', '.yml', '.jsp', '.tld', '.tag',
              '.xsl', '.vm', '.ftl', '.js', '.ts', '.json', '.css', '.html'}


def selected(name, prefix):
    base = {'': 'app/src/main/', 'rest': 'src/main/', 'angular': 'src/'}[prefix]
    return (name in {'pom.xml', 'app/pom.xml', 'package.json', 'angular.json'} or
            (name.startswith(base) and Path(name).suffix.lower() in EXTENSIONS and
             not name.endswith('.spec.ts') and '/testing/' not in name))


def prepare(case, dest, cache):
    dest.mkdir(parents=True, exist_ok=False)
    for repo, sha, prefix in PINS[case]:
        path = cache / repo.split('/')[1]
        git = ['git', '-C', str(path)]
        if not path.exists():
            subprocess.run(['git', 'init', '-q', '--bare', str(path)], check=True)
            subprocess.run(git + ['fetch', '--depth=1', f'https://github.com/{repo}.git', sha], check=True)
        with tempfile.TemporaryFile() as archive:
            subprocess.run(git + ['archive', '--format=tar', sha], stdout=archive, check=True)
            archive.seek(0)
            with tarfile.open(fileobj=archive) as tar:
                for entry in tar:
                    if not entry.isfile() or not selected(entry.name, prefix):
                        continue
                    target = dest / prefix / entry.name
                    if not target.resolve().is_relative_to(dest.resolve()):
                        raise ValueError(entry.name)
                    content = tar.extractfile(entry).read()
                    try:
                        content.decode('utf8')
                    except UnicodeDecodeError:
                        print('skip non-UTF-8', entry.name)
                        continue
                    if b'\0' in content or not content or len(content) > 1024 * 1024:
                        print('skip binary, empty or oversized', entry.name)
                        continue
                    target.parent.mkdir(parents=True, exist_ok=True)
                    target.write_bytes(content)
    files, scope = source_manifest(case, dest)
    print(case, len(files), scope)


SCOPES = {
    'roller': '5bff003777ca99faeb3aba80aadecb37ac1dfd9c21ff66920c8c9a7b9c45a89a',
    'petclinic': 'f3807246d9d4d61e806118b1a67eacbf0840057196608da7f27e6d4533245ea2'
}


def source_manifest(case, dest):
    if any(p.is_symlink() for p in dest.rglob('*')):
        raise ValueError('Unexpected symlink in source package')
    files = {p.relative_to(dest).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest()
             for p in sorted(dest.rglob('*')) if p.is_file()}
    digest = hashlib.sha256(json.dumps(files, sort_keys=True).encode()).hexdigest()
    if digest != SCOPES[case]:
        raise ValueError('Source paths or bytes differ from the pinned production scope: ' + case)
    return files, digest


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('dest', type=Path)
    parser.add_argument('--cache', type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        for case in PINS:
            prepare(case, args.dest / case, args.cache or Path(tmp))
