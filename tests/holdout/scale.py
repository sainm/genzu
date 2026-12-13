"""Opt-in synthetic Studio pressure regression. No live model or human review."""
import argparse
import csv
from io import BytesIO, StringIO
import json
from math import ceil
from pathlib import Path
import re
from statistics import median
import sys
from tempfile import TemporaryDirectory
from time import perf_counter
from zipfile import ZipFile

from replay import HERE, check, digest, mcp, server, write


def workload(n):
    # One generated family of Java policy classes; production-like bytes, not business complexity.
    for i in range(n):
        key = f'{i:04d}'
        tiers = ''.join(f'            case {j}: return amount <= {10000 + i + j} && !suspended; // 取引区分 {j}\n'
                        for j in range(96))
        yield dict(relativePath=f'src/main/java/credit/Limit{key}.java', sourceSetId='credit',
                   text=f'''package credit;
final class Limit{key} {{
    boolean accepts(int type, long amount, boolean suspended) {{
        if (amount < 0) return false;
        switch (type) {{
{tiers}            default: return false;
        }}
    }}
}}
''')


def use_case(key, proof):
    limit = 10000 + int(key)
    fields = dict(useCaseId='UC-LIMIT-' + key, title=f'取引先 {key} の取引区分 0 の与信判定',
                  businessBasis='implementation', actors='与信判定の呼出元',
                  workflow='取引区分・金額・停止状態を指定し、判定結果を受け取る。',
                  rules=f'停止中でなく、金額が 0 以上 {limit} 以下のときだけ許可する。',
                  exceptions='停止中、上限超過または負の金額なら否決する。',
                  entry=f'Limit{key}.accepts', processing='負額を除外後、区分 0 の条件を判定する。',
                  data='引数 type、amount、suspended を参照する。', transaction='この判定処理は書込みを行わない。',
                  writeOutcome='read_only',
                  failure='条件外では false を返す。', regression=f'停止なしで {limit} は可、{limit+1} は不可。')
    return dict(id='case-' + key, profileId='use_case', sectionId='main', status='observed',
                fields=fields, text=fields['title'], sourceRefs=[proof],
                claimEvidence={k: [proof['evidenceId']] for k in ('workflow', 'entry', 'processing', 'rules', 'exceptions', 'data', 'transaction', 'failure', 'writeOutcome')})


def generate(tool, snap, plan):
    paths = {f['sourceId']: f['relativePath'] for f in snap['files']}
    cases = []
    summaries = {
        'book_overview': dict(purpose='取引区分 0 の与信判定例', actors='与信判定の呼出元',
                              workflow='指定金額と停止状態を確認する。', rules='上限以内か判定する。',
                              exceptions='停止中なら否決する。'),
        'technical_overview': dict(architecture='Java の与信判定クラス群', components='Limit クラス',
                                   sharedServices='引数による真偽判定', boundaries='呼出元の処理境界は未確認。')
    }
    for expected in plan['units']:
        claim = tool('claim_generation_unit')
        unit = claim['unit']
        check(unit['unitId'] == expected['unitId'], 'Unexpected generation order')
        p = unit['profileId']
        lease = dict(unitId=unit['unitId'], leaseId=claim['leaseId'])
        if p == 'use_case':
            for start in range(0, len(cases), 32):
                tool('complete_generation_unit', result=dict(**lease, statements=cases[start:start + 32],
                                                             partial=start + 32 < len(cases)))
            continue
        if p == 'implementation_map':
            source = unit['sourceIds'][0]
            key = Path(paths[source]).stem.removeprefix('Limit')
            args = dict(sourceId=source, startLine=2, endLine=6)
            evidence = tool('read_source', **args)['evidence']
            check(evidence['snapshotId'] == snap['snapshotId'] and
                  f'case 0: return amount <= {10000 + int(key)}' in evidence['excerpt'], 'Wrong evidence')
            proof = dict(**args, evidenceId=evidence['evidenceId'], side='implementation')
            cases.append(use_case(key, proof))
        else:
            proof = cases[0]['sourceRefs'][0]
        row = dict(id='sample', profileId=p, sectionId=unit['sectionId'], status='observed',
                   sourceRefs=[proof], text=cases[-1]['text'] if p == 'implementation_map' else '与信判定の標本')
        if p in summaries:
            row['fields'] = summaries[p]
        tool('complete_generation_unit', result=dict(**lease, statements=[row]))
    workflow = tool('assemble_generation')['workflow']
    check(workflow['draft']['origin'] == 'generated', 'Unexpected draft origin')
    return workflow['revision'], cases


def verify(raw, kind, flow, cases, sources):
    ids = {row['fields']['useCaseId'] for row in cases}
    refs = {row['sourceRefs'][0]['evidenceId'] for row in cases}
    with ZipFile(BytesIO(raw)) as z:
        manifest = json.loads(z.read('delivery-manifest.json'))
        check(manifest['outputKind'] == kind and manifest['documentVersion'] == flow['revision'] and
              manifest['runId'] == flow['runId'] and manifest['snapshotId'] == flow['snapshotId'], 'Wrong export')
        check(set(manifest['deliveryScope']['useCaseIds']) == ids, 'Wrong delivery scope')
        names = ['delivery-manifest.json'] + [item['path'] for item in manifest['files']]
        check(sorted(names) == sorted(z.namelist()) and len(names) == len(set(names)), 'Wrong ZIP inventory')
        for item in manifest['files']:
            data = z.read(item['path'])
            check(len(data) == item['size'] and digest(data) == item['sha256'], item['path'])
        for name in ('business-spec', 'technical-design'):
            md = z.read(name + '.md').decode().replace('\\-', '-')
            with ZipFile(BytesIO(z.read(name + '.xlsx'))) as report:
                xml = ''.join(report.read(n).decode() for n in report.namelist() if n.endswith('.xml'))
            for content in (md, xml):
                check(set(re.findall(r'UC-LIMIT-\d{4}', content)) == ids, 'Unpaired ' + name)
        proof_rows = csv.DictReader(StringIO(z.read('evidence.csv').decode('utf-8-sig')))
        check({r['根拠 ID'] for r in proof_rows} == refs, 'Missing evidence')
        rows = list(csv.DictReader(StringIO(z.read('source-register.csv').decode('utf-8-sig'))))
        check(len(rows) == len(sources) and {r['資料 ID']: r['索引本文 SHA-256'] for r in rows} == sources,
              'Sources missing, leaked or modified')


def exercise(binary, folder, count):
    stats = dict(files=count, synthetic=True, liveAgent=False, humanReview=False, httpHwmKiB=[], mcpHwmKiB=[])

    def observe(key):
        def record(pid):
            try:
                found = re.search(r'VmHWM:\s+(\d+) kB', Path(f'/proc/{pid}/status').read_text())
                stats[key].append(int(found[1]) if found else None)
            except OSError:
                stats[key].append(None)
        return record

    sources = list(workload(count))
    hashes = {s['relativePath']: digest(s['text'].encode()) for s in sources}
    stats['sourceBytes'] = sum(len(s['text'].encode()) for s in sources)
    start = perf_counter()
    last = start

    def mark(name):
        nonlocal last
        end = perf_counter()
        stats[name + 'Seconds'] = round(end - last, 3)
        print(count, name, stats[name + 'Seconds'], file=sys.stderr, flush=True)
        last = end

    def launch():
        return server(binary, data_dir=folder, observe=observe('httpHwmKiB'))

    with launch() as (http, env):
        snap = http('/snapshots', dict(files=sources, excluded=[]))
        del sources
        mark('import')
        check({f['relativePath']: f['contentHash'] for f in snap['files']} == hashes, 'Incomplete snapshot')
        hashes = {f['sourceId']: f['contentHash'] for f in snap['files']}
        run = http('/runs', dict(snapshotId=snap['snapshotId'], target='与信判定の合成負荷試験',
                                 idempotencyKey='load', studio=dict(sourceSetIds=['credit'])))['runId']
        route = '/runs/' + run
        plan = http(route + '/generation', {})
        check(plan['scope']['indexedCount'] == count and
              {s for u in plan['units'] for s in u['sourceIds']} == set(hashes), 'Partial plan')
        stats['units'] = len(plan['units'])
        mark('plan')
        with mcp(binary, env, run, observe=observe('mcpHwmKiB')) as tool:
            revision, cases = generate(tool, snap, plan)
        flow = http(route + '/workflow')
        check(flow['revision'] == revision and flow['snapshotId'] == snap['snapshotId'], 'Assembly mismatch')
        rows = flow['draft']['statements']
        stats.update(runId=run, snapshotId=snap['snapshotId'], useCases=len(cases), statements=len(rows))
        check(len(rows) == 2 * len(cases) + 2, 'Missing rows')
        mark('scriptedMcp')
        batch = max(1, ceil(len(rows) / 48))
        chunks = [rows[i:i + batch] for i in range(0, len(rows), batch)]
        accepted = set()
        durations = []

        def review(http, flow, index):
            decisions = [dict(statementId=r['id'], decision='confirmed') for r in chunks[index]]
            op = dict(expectedRevision=flow['revision'], idempotencyKey=f'save-{index}',
                      reviewer='合成試験', decisions=decisions)
            t = perf_counter()
            saved = http(route + '/review-decisions', op)
            durations.append(round((perf_counter() - t) * 1000, 3))
            accepted.update(d['statementId'] for d in decisions)
            check(saved['revision'] == flow['revision'] + 1 and
                  saved['state'] == ('reviewed' if len(accepted) == len(rows) else 'review_ready') and
                  {d['statementId'] for d in saved['review']['decisions'] if d['decision'] == 'confirmed'} == accepted,
                  'Lost or unexpected decision')
            return saved, op

        split = len(chunks) // 2
        for i in range(split):
            flow, op = review(http, flow, i)
        checkpoint = flow
    with launch() as (http, _):
        status = route + '/workflow'
        check(http(status) == checkpoint, 'Restart lost progress')
        check(http(route + '/review-decisions', op) == checkpoint, 'Retry changed result')
        http(route + '/review-decisions', dict(op, idempotencyKey='stale'), 409)
        check(http(status) == checkpoint, 'Stale save changed state')
        for i in range(split, len(chunks)):
            flow, _ = review(http, flow, i)
        check(http(status + '?revision=' + str(checkpoint['revision'])) == checkpoint, 'History changed')
        stats.update(reviewSaves=len(durations), finalRevision=flow['revision'], batchRows=batch,
                     firstSaveMs=durations[0], medianSaveMs=round(median(durations), 3), maxSaveMs=max(durations),
                     lastSaveMs=durations[-1], p95SaveMs=sorted(durations)[ceil(.95 * len(durations)) - 1],
                     reviewSaveMs=durations)
        mark('reviewsWithRestart')
        draft = http(route + '/export?kind=draft&revision=' + str(flow['revision']))
        mark('draftZip')
        verify(draft, 'draft', flow, cases, hashes)
        mark('draftVerification')
        limited = http(route + '/deliveries/limited', dict(revision=flow['revision'],
                       useCaseIds=[row['fields']['useCaseId'] for row in cases]))
        mark('limitedZip')
        verify(limited, 'limited', flow, cases, {r['sourceRefs'][0]['sourceId']: hashes[r['sourceRefs'][0]['sourceId']]
                                                 for r in cases})
        stats.update(draftBytes=len(draft), limitedBytes=len(limited), limitedSha256=digest(limited))
        mark('limitedVerification')
    with launch() as (http, _):
        receipts = http(route + '/deliveries')
        check(len(receipts) == 1 and receipts[0]['sha256'] == digest(limited), 'Wrong receipt')
        check(http(route + '/deliveries/' + receipts[0]['deliveryId'] + '/download') == limited, 'Receipt changed')
        mark('receiptAfterRestart')
    stats.update(totalSeconds=round(perf_counter() - start, 3), restarts=2,
                 workspaceBytes=sum(p.stat().st_size for p in folder.rglob('*') if p.is_file()))
    return stats


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('output', type=Path)
    parser.add_argument('--bin', type=Path, default=HERE.parents[1] / 'server/target/debug/genzu')
    parser.add_argument('--sizes', nargs='+', type=int, default=[960, 4320])
    args = parser.parse_args()
    check(len(args.sizes) == len(set(args.sizes)) and all(48 <= n <= 6000 for n in args.sizes), 'Use 48–6000 files')
    args.output.mkdir(parents=True, exist_ok=False)
    for size in args.sizes:
        with TemporaryDirectory() as tmp:
            result = exercise(args.bin.resolve(), Path(tmp), size)
        write(args.output / f'{size}.json', result)
        print(json.dumps(result), flush=True)
