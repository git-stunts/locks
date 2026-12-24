"""Guarded checks for installing and replacing the Bash executable."""

import os
import shutil
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / 'bin/git-locks'
PREVIOUS = b'#!/usr/bin/env bash\nprintf "previous\\n"\n'


class Install(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix='locks-install-')
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.prefix = self.root / 'prefix'
        self.destination = self.prefix / 'bin/git-locks'
        self.tools = self.root / 'tools'
        self.tools.mkdir()

    def install(self, **overrides):
        return subprocess.run(
            ['make', 'install', f'PREFIX={self.prefix}'], cwd=ROOT, text=True,
            capture_output=True, check=False, env=os.environ | overrides,
        )

    def previous(self):
        self.destination.parent.mkdir(parents=True)
        self.destination.write_bytes(PREVIOUS)
        self.destination.chmod(0o755)

    def install_with_shim(self, behavior):
        # Inject a failure or observe the live executable at the copy boundary.
        # The shim runs inside the foreground recipe, so no timing assumption is needed.
        shim = self.tools / 'install'
        shim.write_text("""#!/usr/bin/env python3
import os
import subprocess
import sys
from pathlib import Path

live = Path(os.environ['LIVE_EXECUTABLE'])
output = Path(sys.argv[-1])
if os.environ['INSTALL_TEST'] == 'fail':
    output.write_bytes(b'incomplete replacement')
    sys.exit('injected partial install')
assert live.read_bytes() == b'#!/usr/bin/env bash\\nprintf "previous\\\\n"\\n'
assert output.parent.parent == live.parent, "stage directory is outside the destination bin directory"
assert output.parent.stat().st_dev == live.stat().st_dev
subprocess.run([os.environ['REAL_INSTALL'], *sys.argv[1:]], check=True)
assert output.read_bytes() == Path(sys.argv[-2]).read_bytes()
assert os.access(output, os.X_OK)
Path(os.environ['STAGED_INODE']).write_text(str(output.stat().st_ino))
assert live.read_bytes() == b'#!/usr/bin/env bash\\nprintf "previous\\\\n"\\n'
""")
        shim.chmod(0o755)
        real_install = shutil.which('install')
        self.assertIsNotNone(real_install)
        return self.install(
            PATH=f'{self.tools}{os.pathsep}{os.environ["PATH"]}',
            REAL_INSTALL=real_install, LIVE_EXECUTABLE=str(self.destination), INSTALL_TEST=behavior,
            STAGED_INODE=str(self.root / 'staged-inode'),
        )

    def assert_installed(self):
        self.assertEqual(self.destination.read_bytes(), SOURCE.read_bytes())
        self.assertEqual(stat.S_IMODE(self.destination.stat().st_mode), 0o755)
        self.assertEqual(list(self.destination.parent.iterdir()), [self.destination])

    def test_fresh_install(self):
        result = self.install()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assert_installed()

    def test_upgrade_stages_complete_executable_beside_the_live_path(self):
        self.previous()
        with self.destination.open('rb') as previous:
            result = self.install_with_shim('observe')
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(previous.read(), PREVIOUS)
        self.assertEqual(self.destination.stat().st_ino, int((self.root / 'staged-inode').read_text()))
        self.assert_installed()

    def test_partial_copy_preserves_previous_executable(self):
        self.previous()
        result = self.install_with_shim('fail')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('injected partial install', result.stderr)
        self.assertEqual(self.destination.read_bytes(), PREVIOUS)
        self.assertEqual(stat.S_IMODE(self.destination.stat().st_mode), 0o755)
        self.assertEqual(list(self.destination.parent.iterdir()), [self.destination])


if __name__ == '__main__':
    subprocess.run(['node', str(ROOT / 'scripts/require-docker.mjs')], check=True)
    unittest.main()
