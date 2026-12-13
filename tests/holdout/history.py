"""Synthetic long-Run append/restart probe. Not live AI or a human review."""
import argparse
import json
from pathlib import Path
from statistics import median
from tempfile import TemporaryDirectory
from time import perf_counter

from scale import HERE, check, generate, mcp, server, workload


def exercise(binary, folder, files, saves):
    with server(binary, data_dir=folder) as (http, env):
        snap = http('/snapshots', dict(files=list(workload(files)), excluded=[]))
        run = http('/runs', dict(snapshotId=snap['snapshotId'], target='与信判定の合成負荷試験',
                                 idempotencyKey='load', studio=dict(sourceSetIds=['credit'])))['runId']
        route = '/runs/' + run
        plan = http(route + '/generation', {})
        with mcp(binary, env, run) as tool:
            revision, _ = generate(tool, snap, plan)
        flow = http(route + '/workflow')
        rows = flow['draft']['statements']
        # Keep the business content and decision count constant: isolate history length.
        decisions = [dict(statementId=rows[0]['id'], decision='confirmed')]
        elapsed = []
        for i in range(saves):
            op = dict(expectedRevision=flow['revision'], idempotencyKey=f'save-{i}',
                      reviewer='合成試験', decisions=decisions)
            start = perf_counter()
            flow = http(route + '/review-decisions', op)
            elapsed.append((perf_counter() - start) * 1000)
            check(flow['revision'] == revision + i + 1, 'Unexpected revision')
            if i == 0:
                first, saved = op, flow
    with server(binary, data_dir=folder) as (http, _):
        check(http(route + '/workflow') == flow, 'Restart lost latest revision')
        check(http(route + '/review-decisions', first) == saved, 'Old replay returned wrong revision')
        http(route + '/review-decisions', dict(first, expectedRevision=flow['revision']), 409)
        check(http(route + '/workflow') == flow, 'Replay or conflict changed latest revision')
    return dict(synthetic=True, liveAgent=False, humanReview=False, files=files, statements=len(rows),
                saves=saves, finalRevision=flow['revision'], first10MedianMs=round(median(elapsed[:10]), 3),
                last10MedianMs=round(median(elapsed[-10:]), 3), totalSaveMs=round(sum(elapsed), 3),
                workspaceBytes=sum(f.stat().st_size for f in folder.rglob('*') if f.is_file()))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--bin', type=Path, default=HERE.parents[1] / 'server/target/debug/genzu')
    parser.add_argument('--saves', type=int, default=2001)
    parser.add_argument('--files', type=int, default=48)
    args = parser.parse_args()
    check(48 <= args.files <= 6000 and args.saves >= 10, 'Use 48–6000 files and at least 10 saves')
    with TemporaryDirectory() as tmp:
        print(json.dumps(exercise(args.bin.resolve(), Path(tmp), args.files, args.saves)))
