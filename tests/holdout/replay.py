"""Replay one independently authored case over Genzu HTTP and stdio MCP. No model invocation."""
import argparse
from contextlib import contextmanager, nullcontext
import csv
import hashlib
from http.client import HTTPConnection
import io
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time
from zipfile import ZipFile

from prepare import PINS, source_manifest
from oracle import RULES

HERE = Path(__file__).resolve().parent
CASES = {'roller': ('UC-ROLL-01', '記事の公開'), 'petclinic': ('UC-PET-01', '診療履歴の新規登録')}


def check(condition, reason):
    if not condition:
        raise ValueError(reason)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def write(path, value):
    with path.open('x', encoding='utf8') as f:
        json.dump(value, f, indent=2, ensure_ascii=False)
        f.write('\n')


def _stop(proc, observe):
    try:
        if observe:
            observe(proc.pid)
    finally:
        proc.terminate()


@contextmanager
def server(binary, *, data_dir=None, observe=None):
    with (tempfile.TemporaryDirectory() if data_dir is None else nullcontext(str(data_dir))) as tmp:
        env = dict(os.environ, GENZU_DATA_DIR=tmp, GENZU_PORT='0', GENZU_REQUIRE_STUDIO='1')
        with subprocess.Popen([binary], env=env, stdout=subprocess.PIPE) as proc:
            try:
                line = proc.stdout.readline().decode().strip()
                match = re.fullmatch(r'Genzu: http://127\.0\.0\.1:(\d+)/?', line)
                check(match, 'Could not start isolated local Genzu server')

                def http(route, body=None, expected=200):
                    conn = HTTPConnection('127.0.0.1', int(match[1]), timeout=180)
                    try:
                        conn.request('POST' if body is not None else 'GET', '/api/v1/projects/workspace' + route,
                                     json.dumps(body, ensure_ascii=False).encode() if body is not None else None,
                                     {'X-Genzu-Local': '1', 'Content-Type': 'application/json'})
                        response = conn.getresponse()
                        raw = response.read()
                        check(response.status == expected, f'{route}: HTTP {response.status}: {raw[:512]!r}')
                        if expected == 200:
                            return raw if raw.startswith(b'PK') else json.loads(raw)
                    finally:
                        conn.close()

                yield http, env
            finally:
                _stop(proc, observe)


@contextmanager
def mcp(binary, env, run, *, observe=None):
    with subprocess.Popen([binary, 'mcp'], env=dict(env, GENZU_RUN_ID=run),
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        seq = 0

        def rpc(method, params, notify=False):
            nonlocal seq
            seq += 1
            packet = dict(jsonrpc='2.0', method=method, params=params)
            if not notify:
                packet['id'] = seq
            proc.stdin.write(json.dumps(packet, ensure_ascii=False).encode() + b'\n')
            proc.stdin.flush()
            if not notify:
                result = json.loads(proc.stdout.readline())
                check(result.get('id') == seq and not result.get('error'), result.get('error'))
                return result['result']

        def tool(name, **kwargs):
            result = rpc('tools/call', dict(name='genzu_' + name, arguments=dict(runId=run, **kwargs)))
            check(not result.get('isError'), f'{name}: {str(result.get("content"))[:600]}')
            return result['structuredContent']

        try:
            rpc('initialize', dict(protocolVersion='2025-11-25', capabilities={},
                                   clientInfo=dict(name='genzu-holdout-replay', version='1')))
            rpc('notifications/initialized', {}, True)
            yield tool
        finally:
            _stop(proc, observe)


def check_recorded_contract(recorded, *, delivery=False):
    """Flag historical fixtures; do not manufacture citations or re-grade them as current."""
    gaps = {}
    for fields, claims in recorded:
        missing = ['claimEvidence.' + key for key in ('workflow', 'entry', 'processing') if not claims.get(key)]
        if delivery and not fields.get('writeOutcome'):
            missing.append('writeOutcome')
        if missing:
            gaps[fields['useCaseId']] = missing
    if gaps:
        raise SystemExit(json.dumps(dict(status='prior_contract', missing=gaps, replayed=False,
            semanticAcceptance='not_assessed', liveAgent=False,
            action='Re-author the missing fields with independent source evidence. Previous scores are historical.')))


def submit(tool, snapshot, texts, draft, plan):
    # Never send the reviewer rubric or benchmark to MCP.
    files = {f['relativePath']: f['sourceId'] for f in snapshot['files']}
    limits = tool('get_generation_guide')['templates'].get('sourceRefLimits', {'default': 12})
    check(len(draft['evidence']) <= limits.get('use_case', limits['default']), 'Server UC citation limit exceeded')
    refs = {}
    for key, (path, start, end) in draft['evidence'].items():
        args = dict(sourceId=files[path], startLine=start, endLine=end)
        evidence = tool('read_source', **args)['evidence']
        lines = texts[path].replace('\r\n', '\n').removesuffix('\n').split('\n')
        check(evidence['snapshotId'] == snapshot['snapshotId'] and
              evidence['excerpt'] == '\n'.join(lines[start-1:end]), f'Citation mismatch: {key}')
        refs[key] = dict(**args, evidenceId=evidence['evidenceId'], side='implementation')
    claims = {k: [refs[x]['evidenceId'] for x in keys] for k, keys in draft['claims'].items()}
    keys = {'book_overview': 'business', 'technical_overview': 'technical', 'use_case': 'uc'}
    seen = set()
    blocked = 0
    while True:
        lease = tool('claim_generation_unit')
        unit = lease.get('unit')
        if not unit:
            break
        check(unit['unitId'] not in seen, 'Unexpected duplicate lease')
        seen.add(unit['unitId'])
        result = dict(unitId=unit['unitId'], leaseId=lease['leaseId'])
        profile = unit['profileId']
        if profile in keys:
            section = keys[profile]
            row = dict(id=section, profileId=profile, sectionId=unit['sectionId'], status='observed',
                       fields=draft[section], sourceRefs=list(refs.values())[:limits.get(profile, limits['default'])],
                       text=draft['uc']['title'])
            if section == 'uc':
                row['claimEvidence'] = claims
            result['statements'] = [row]
        else:
            # The trial samples a single business path, never all chapters of the application.
            result['blockedReason'] = '今回の標本は一用例のみ。この章全体の適用範囲と網羅性は未確認。'
            blocked += 1
        tool('complete_generation_unit', result=result)
    check(len(seen) == len(plan['units']) == blocked + 3, 'Incomplete generation plan')
    flow = tool('assemble_generation')['workflow']
    check(flow['draft']['origin'] == 'generated', 'Expected assembled generation')
    return flow['revision'], blocked, {ref['evidenceId'] for ref in refs.values()}


def validate_zip(raw, run, snapshot, uc, refs):
    with ZipFile(io.BytesIO(raw)) as z:
        manifest = json.loads(z.read('delivery-manifest.json'))
        check(manifest['outputKind'] == 'draft' and manifest['runId'] == run and
              manifest['snapshotId'] == snapshot['snapshotId'], 'Not a draft of this exact Run')
        names = [item['path'] for item in manifest['files']] + ['delivery-manifest.json']
        check(len(set(names)) == len(names) and sorted(names) == sorted(z.namelist()), 'ZIP inventory mismatch')
        for item in manifest['files']:
            data = z.read(item['path'])
            check(len(data) == item['size'] and digest(data) == item['sha256'], item['path'])
        for book in ('business-spec', 'technical-design'):
            check(uc.encode() in z.read(book + '.md').replace(b'\\-', b'-'), 'Missing paired UC in ' + book)
            with ZipFile(io.BytesIO(z.read(book + '.xlsx'))) as sheet:
                check(any(uc.encode() in sheet.read(n) for n in sheet.namelist() if n.endswith('.xml')),
                      'Missing paired UC in spreadsheet: ' + book)
        entries = csv.DictReader(io.StringIO(z.read('evidence.csv').decode('utf-8-sig')))
        check({r['根拠 ID'] for r in entries} == refs, 'Citation set changed at export')
        sources = csv.DictReader(io.StringIO(z.read('source-register.csv').decode('utf-8-sig')))
        check({r['資料 ID']: r['索引本文 SHA-256'] for r in sources} ==
              {f['sourceId']: f['contentHash'] for f in snapshot['files']}, 'Source manifest changed')


def replay(binary, case, source, submission, dest):
    uc, title = CASES[case]
    raw = submission.read_bytes()
    draft = json.loads(raw)
    check(draft['uc']['useCaseId'] == uc and draft['uc']['businessBasis'] == 'implementation',
          'Wrong case or non-source basis')
    check_recorded_contract([(draft['uc'], draft['claims'])])
    files, scope = source_manifest(case, source)
    texts = {path: (source / path).read_bytes().decode('utf8') for path in files}
    check(all(digest(t.encode()) == files[k] for k, t in texts.items()), 'Input changed after scope check')
    body = [dict(relativePath=k, sourceSetId=k.split('/')[0], text=v) if case == 'petclinic' else
            dict(relativePath=k, sourceSetId=case, text=v) for k, v in texts.items()]
    started = time.monotonic()
    with server(binary) as (http, env):
        snap = http('/snapshots', dict(files=body, excluded=[]))
        sid = snap['snapshotId']
        check(len(snap['files']) == len(files), 'Incomplete import')
        groups = sorted({f['sourceSetId'] for f in body})
        run = http('/runs', dict(snapshotId=sid, idempotencyKey=f'holdout-{case}-{digest(raw)[:16]}', target=title,
                                 studio=dict(sourceSetIds=groups)))['runId']
        route = '/runs/' + run
        plan = http(route + '/generation', dict(sourceSetIds=[]))
        check(plan['scope']['indexedCount'] == len(files), 'Partial Run')
        print(case, 'sources:', len(files), 'units:', len(plan['units']), flush=True)
        with mcp(binary, env, run) as tool:
            revision, blocked, refs = submit(tool, snap, texts, draft, plan)
        export = route + '/export?revision=' + str(revision)
        book = http(export + '&kind=draft')
        validate_zip(book, run, snap, uc, refs)
        http(export + '&kind=handoff', expected=422)
        replay_seconds = round(time.monotonic() - started, 3)
        # Fixture mode is intentional even when a model originally wrote the supplied answer.
        report = http(route + '/evaluations', dict(revision=revision, useCaseId=uc, mode='fixture',
                      model='prerecorded-author', client='genzu-holdout-replay',
                      rubric=dict(name=title, checks=RULES[case])))
        check(report['semanticAcceptance'] == 'fixture_only' and report['total'] == len(RULES[case]),
              'Unexpected grading mode')
        summary = dict(case=case, sourcePins=PINS[case], scopeSha256=scope, files=len(files),
                       runId=run, snapshotId=sid, answerSha256=digest(raw), packageSha256=digest(book),
                       pairedUseCase=uc, blockedChapters=blocked, citations=len(refs), replaySeconds=replay_seconds,
                       matched=report['passed'], total=report['total'],
                       unmatched=[r['id'] for r in report['checks'] if not r['passed']],
                       humanReviewMinutes=None, semanticAcceptance=report['semanticAcceptance'], liveAgent=False)
        dest.mkdir(parents=True, exist_ok=False)
        (dest / 'draft.zip').write_bytes(book)
        write(dest / 'evaluation.json', report)
        write(dest / 'summary.json', summary)
        print(json.dumps(summary, indent=2))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('case', choices=CASES)
    parser.add_argument('input', type=Path)
    parser.add_argument('output', type=Path)
    parser.add_argument('--answer', type=Path)
    parser.add_argument('--bin', type=Path, default=HERE.parents[1] / 'server/target/debug/genzu')
    a = parser.parse_args()
    replay(a.bin.resolve(), a.case, a.input / a.case, a.answer or HERE / (a.case + '-draft.json'), a.output)
