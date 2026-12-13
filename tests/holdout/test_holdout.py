"""Offline checks. Synthetic answers must never produce a human acceptance record."""
from contextlib import redirect_stdout
import hashlib
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZipFile

from prepare import selected, source_manifest
from reader import session
from replay import check_recorded_contract, validate_zip


class Holdout(unittest.TestCase):
    def test_prior_contract_is_not_a_successful_replay(self):
        uc = dict(useCaseId='UC-RELEASE')
        with self.assertRaises(SystemExit) as stopped:
            check_recorded_contract([(uc, {})], delivery=True)
        report = json.loads(str(stopped.exception))
        self.assertFalse(report['replayed'])
        self.assertEqual(report['status'], 'prior_contract')
        self.assertEqual(report['missing']['UC-RELEASE'],
                         ['claimEvidence.workflow', 'claimEvidence.entry', 'claimEvidence.processing', 'writeOutcome'])
        self.assertEqual(report['semanticAcceptance'], 'not_assessed')
        check_recorded_contract([(uc, {'workflow': ['a'], 'entry': ['b'], 'processing': ['c']})])

    def test_excludes_non_production_and_rejects_unpinned_input(self):
        for path in ['src/app/component.spec.ts', 'src/testing/helper.ts', 'README.md', 'docs/index.html']:
            self.assertFalse(selected(path, 'angular'))
        self.assertFalse(selected('app/src/test/PublishTest.java', ''))
        self.assertTrue(selected('app/src/main/java/Publish.java', ''))
        with tempfile.TemporaryDirectory() as dest:
            (Path(dest) / 'extra.java').write_text('outside')
            with self.assertRaisesRegex(ValueError, 'pinned'):
                source_manifest('roller', Path(dest))

    def test_no_cross_book_leak_or_automated_credit(self):
        with tempfile.TemporaryDirectory() as dest:
            path = Path(dest)
            book = path / 'draft.zip'
            with ZipFile(book, 'w') as z:
                z.writestr('business-spec.md', 'BUSINESS')
                z.writestr('technical-design.md', 'TECHNICAL')
            info = dict(case='roller', runId='isolated', packageSha256=hashlib.sha256(book.read_bytes()).hexdigest())
            (path / 'summary.json').write_text(json.dumps(info))
            out = io.StringIO()
            with patch('builtins.input', side_effect=['', 'a', 'b', 'c']), redirect_stdout(out), \
                    patch('reader.time.monotonic', side_effect=[10, 160]):
                session(path, 'business', 'A')
            self.assertIn('BUSINESS', out.getvalue())
            self.assertNotIn('TECHNICAL', out.getvalue())
            record = json.loads((path / 'reader-business.json').read_bytes())
            self.assertEqual(record['elapsedMinutes'], 2.5)
            self.assertEqual(record['semanticAcceptance'], 'not_assessed')
            with self.assertRaisesRegex(ValueError, 'different readers'):
                session(path, 'technical', 'A')
            book.write_bytes(b'changed')
            with self.assertRaisesRegex(ValueError, 'changed'):
                session(path, 'technical', 'B')

    def test_rejects_manipulated_draft(self):
        buf = io.BytesIO()
        with ZipFile(buf, 'w') as z:
            z.writestr('business-spec.md', 'tampered')
            z.writestr('delivery-manifest.json', json.dumps(dict(
                outputKind='draft', runId='run', snapshotId='snapshot',
                files=[dict(path='business-spec.md', size=8, sha256='0' * 64)])))
        with self.assertRaisesRegex(ValueError, 'business-spec'):
            validate_zip(buf.getvalue(), 'run', dict(snapshotId='snapshot'), 'UC-1', set())


if __name__ == '__main__':
    unittest.main()
