#!/usr/bin/env python3
"""Exercise observation reporting using only scripted results."""
import contextlib
import importlib.util
import io
import json
import subprocess
import sys
import tempfile
from pathlib import Path
from unittest.mock import patch

source = Path(__file__).with_name('anchored-cas.py')
spec = importlib.util.spec_from_file_location('fixture', source)
fixture = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fixture)


def report():
    with tempfile.TemporaryDirectory() as tmp:
        receipt = Path(tmp) / 'result.json'
        def scripted(case):
            recorded = json.loads(receipt.read_text())
            if case == 'anchored':
                assert recorded['cases'] == []
                return {'case': case}
            assert case == 'stale' and recorded['cases'] == [{'case': 'anchored'}]
            raise ValueError('mock failure')

        with patch.object(fixture.tempfile, 'mkdtemp', return_value=tmp), patch.object(
            fixture, 'observe', side_effect=scripted
        ) as observe, contextlib.redirect_stdout(io.StringIO()) as output:
            try:
                fixture.main()
            except ValueError as error:
                if str(error) != 'mock failure':
                    raise
            except SystemExit as error:
                if __debug__ or not error.code or observe.called or receipt.exists() or output.getvalue():
                    raise AssertionError('unexpected optimized-mode outcome') from error
                return
            else:
                raise AssertionError('reporter returned after failure')
            if not __debug__:
                raise AssertionError('optimized mode reached the mocked observations')
            assert observe.call_count == 2 and not output.getvalue()
            assert receipt.exists(), 'missing partial receipt after mocked failure'
            result = json.loads(receipt.read_text())
            assert result['cases'] == [{'case': 'anchored'}]
            assert result['failure'] == {'case': 'stale', 'diagnostic': 'ValueError: mock failure'}


if __name__ == '__main__':
    if __debug__:
        optimized = subprocess.run([sys.executable, '-O', __file__], check=False)
        report()
        optimized.check_returncode()
    else:
        report()
