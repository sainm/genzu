"""Pinned, source-only Roller regression against Genzu HTTP + stdio MCP, without a live client."""
import argparse
import csv
from io import BytesIO, StringIO
import json
from pathlib import Path
import time
from zipfile import ZipFile

from prepare import PINS, source_manifest
from replay import HERE, check, check_recorded_contract, digest, mcp, server, write
from roller_cases import (BUSINESS, CASES, EVIDENCE, REPAIRED_FAILURE, RETRY, REVIEW,
                          RULE, RULE_ID, SCHEDULE, TECHNICAL)


def read_refs(tool, snapshot, texts):
    files = {f['relativePath']: f['sourceId'] for f in snapshot['files']}
    refs = {}
    for key, (path, start, end) in EVIDENCE.items():
        args = dict(sourceId=files[path], startLine=start, endLine=end)
        read = tool('read_source', **args)
        quote = read['evidence']
        lines = texts[path].replace('\r\n', '\n').split('\n')
        check(quote['snapshotId'] == snapshot['snapshotId'] and read['sourceRole'] == 'implementation'
              and quote['excerpt'] == '\n'.join(lines[start-1:end]), 'Bad quote: ' + key)
        refs[key] = dict(**args, evidenceId=quote['evidenceId'], side='implementation')
    return refs


def case_row(refs, uc, repaired=False):
    fields = dict(useCaseId=uc, ruleIds=RULE_ID, businessBasis='implementation')
    names = {}
    claims = {}
    authored = CASES[uc] if not repaired else dict(CASES[uc], failure=REPAIRED_FAILURE)
    for key, field in authored.items():
        if isinstance(field, tuple):
            field, links = field
            names.update({k: refs[k] for k in links.split()})
            claims[key] = [refs[k]['evidenceId'] for k in links.split()]
        fields[key] = field
    return dict(id=uc, profileId='use_case', sectionId='main', status='observed', text=fields['title'],
                fields=fields, sourceRefs=list(names.values()), claimEvidence=claims)


def generate(tool, refs, plan):
    check('business_rule' not in plan['plannedProfiles'], 'Expected a code-only plan')
    overview_refs = [refs[k] for k in ('branch', 'save', 'tx', 'task', 'catch')]
    seen = set()
    while True:
        claim = tool('claim_generation_unit')
        unit = claim.get('unit')
        if not unit:
            break
        key, profile = unit['unitId'], unit['profileId']
        result = dict(unitId=key, leaseId=claim['leaseId'])
        if not seen:
            addition = dict(**result, profileId='business_rule', sourceRefs=[refs['branch']],
                            reason='投稿権限と投稿日時による共通判断を三つの用例で参照する。',
                            idempotencyKey='add-post-rule', expectedRevision=plan['planRevision'])
            revised = tool('add_generation_chapter', chapter=addition)
            check(revised['planRevision'] == 2 and revised['runId'] == plan['runId'] and
                  revised['snapshotId'] == plan['snapshotId'], 'Not the same managed plan')
        check(key not in seen, 'Duplicate unit')
        seen.add(key)
        if profile == 'use_case':
            result['statements'] = [case_row(refs, uc) for uc in CASES]
        elif profile in ('book_overview', 'technical_overview', 'business_rule'):
            fields = dict(book_overview=BUSINESS, technical_overview=TECHNICAL, business_rule=RULE)[profile]
            text = fields.get('title') or fields.get('purpose') or fields['architecture']
            result['statements'] = [dict(id=profile, profileId=profile, sectionId=unit['sectionId'],
                                         status='observed', fields=fields, text=text,
                                         sourceRefs=[refs['branch']] if profile == 'business_rule' else overview_refs)]
        else:
            result['blockedReason'] = '記事投稿の三用例だけを抽出した。該当章全体の調査は未実施。'
        tool('complete_generation_unit', result=result)
    check(len(seen) == len(plan['units']) + 1, 'Incorrect unit count')
    tool('assemble_generation')


def validate_limited(raw, flow, selected):
    rows = flow['draft']['statements']
    chosen = [r for r in rows if r['profileId'] == 'business_rule' or
              (r['profileId'] == 'use_case' and r['fields']['useCaseId'] in selected)]
    check(len(chosen) == len(selected) + 1, 'Expected one rule and each selected case')
    with ZipFile(BytesIO(raw)) as z:
        manifest = json.loads(z.read('delivery-manifest.json'))
        check(manifest['outputKind'] == 'limited' and manifest['runId'] == flow['runId'] and
              manifest['snapshotId'] == flow['snapshotId'] and manifest['documentVersion'] == flow['revision']
              and set(manifest['deliveryScope']['useCaseIds']) == set(selected)
              and not manifest['deliveryScope']['discoveryComplete'], 'Wrong delivery scope')
        residuals = manifest['deliveryScope']['residuals']
        outside = sum(r['status'] == 'outside_scope' for r in residuals)
        pending = len(residuals) - outside
        check(len(residuals) == sum(r['profileId'] == 'book_coverage' for r in rows) + len(CASES) - len(selected),
              'Residuals should include each blocked unit and each non-selected UC once')
        notice = f'未確認・留保等の記述：{pending} 件。確認済みで交付対象外の用例：{outside} 件。'
        for item in manifest['files']:
            data = z.read(item['path'])
            check(len(data) == item['size'] and digest(data) == item['sha256'], 'Manifest mismatch')
        for name in ('business-spec', 'technical-design'):
            md = z.read(name + '.md').decode().replace('\\-', '-')
            with ZipFile(BytesIO(z.read(name + '.xlsx'))) as workbook:
                xml = b''.join(workbook.read(n) for n in workbook.namelist() if n.endswith('.xml')).decode()
            for body in (md, xml):
                check(notice in body and '本文への未採用事項：0 件' not in body, 'Misleading residual count')
                for uc, spec in CASES.items():
                    check((spec['title'] in body) == (uc in selected) and (uc in body) == (uc in selected),
                          name + ': narrative scope ' + uc)
            check(md.count('[共通ルール ' + RULE_ID + ']') == len(selected), 'Missing rule links')
            if name == 'business-spec':
                check(md.count('#### ' + RULE_ID) == 1, 'Expected one shared rule heading')
            elif RETRY in selected:
                expected = next(r['fields']['failure'] for r in chosen if r['profileId'] == 'use_case'
                                and r['fields']['useCaseId'] == RETRY)
                check(expected in md and expected in xml, 'Stale technical chapter')
        # The residual appendix may list omitted UC IDs; no evidence or prose for them may be shipped.
        def table(name):
            return list(csv.DictReader(StringIO(z.read(name).decode('utf-8-sig'))))
        actual = table('evidence.csv')
        expected = {(r['id'], q['evidenceId'], q['sourceId'], q['startLine'], q['endLine'],
                     ','.join(sorted(k for k, ids in r.get('claimEvidence', {}).items() if q['evidenceId'] in ids)))
                    for r in chosen for q in r['sourceRefs']}
        got = {(a['記述 ID'], a['根拠 ID'], a['資料 ID'], int(a['開始行']), int(a['終了行']), a['対象項目キー'])
               for a in actual}
        check(len(actual) == len(expected) and got == expected, 'Wrong statement, claim key, or evidence range')
        check({row['資料 ID'] for row in table('source-register.csv')} == {t[2] for t in expected},
              'Unrelated input in source register')
        return len(actual)


def run(binary, source, dest):
    check_recorded_contract(((dict(fields, useCaseId=uc),
        {key: value[1] for key, value in fields.items() if isinstance(value, tuple)})
        for uc, fields in CASES.items()), delivery=True)
    files, scope = source_manifest('roller', source)
    texts = {k: (source / k).read_bytes().decode() for k in files}
    check(all(digest(s.encode()) == files[k] for k, s in texts.items()), 'Source changed')
    body = [dict(relativePath=k, sourceSetId='roller', text=v) for k, v in texts.items()]
    times = {}
    outputs = {}

    def timed(label, call, *args, **kwargs):
        start = time.monotonic()
        result = call(*args, **kwargs)
        times[label] = round(time.monotonic() - start, 4)
        return result

    with server(binary) as (http, env):
        snap = timed('import', http, '/snapshots', dict(files=body, excluded=[]))
        sid = snap['snapshotId']
        created = timed('createRun', http, '/runs', dict(snapshotId=sid, target='記事の投稿から保存異常時の確認まで',
                       idempotencyKey='roller-multicase', studio=dict(sourceSetIds=['roller'])))
        rid = created['runId']

        def api(route, body=None, expected=200):
            return http('/runs/' + rid + route, body, expected)

        def decide(flow, decisions, key):
            return timed(key, api, '/review-decisions', dict(expectedRevision=flow['revision'], idempotencyKey=key,
                         reviewer='回帰試験（自動処置）', decisions=decisions))

        def issue(flow, cases, key):
            raw = timed(key, api, '/deliveries/limited', dict(revision=flow['revision'], useCaseIds=cases))
            count = validate_limited(raw, flow, cases)
            outputs[key] = (raw, dict(sha256=digest(raw), size=len(raw), revision=flow['revision'],
                                      cases=cases, evidenceRows=count))

        plan = timed('plan', api, '/generation', {})
        check(len(snap['files']) == plan['scope']['indexedCount'] == len(files), 'Not the pinned scope')
        with mcp(binary, env, rid) as tool:
            refs = timed('readEvidence', read_refs, tool, snap, texts)
            timed('scriptedGeneration', generate, tool, refs, plan)
        flow = api('/workflow')
        rows = {r['id']: r for r in flow['draft']['statements']}
        rule = next(r for r in rows.values() if r['profileId'] == 'business_rule')
        retry = next(r for r in rows.values() if r['profileId'] == 'use_case' and r['fields']['useCaseId'] == RETRY)

        def confirmed(row):
            return dict(statementId=row['id'], decision='confirmed')

        reviewed = decide(flow, [confirmed(r) for r in rows.values() if r['status'] == 'observed'
                                 and r != rule], 'reviewCases')
        blocked = api('/coverage')
        check(not blocked['limitedAllowed'] and not blocked['formalAllowed'] and
              {r['useCaseId'] for r in blocked['rows'] if r.get('pendingRuleIds') == [RULE_ID]} == set(CASES),
              'Each UC must wait for the shared rule')
        api('/deliveries/limited', dict(revision=reviewed['revision'], useCaseIds=[REVIEW]), 422)
        approved = decide(reviewed, [confirmed(rule)], 'reviewSharedRule')
        initial = api('/generation')
        issue(approved, list(CASES), 'original')
        deferred = decide(approved, [dict(statementId=retry['id'], decision='deferred', reason='画像の後始末を追加照合',
                          nextOwner='調査者', nextAction='後始末の確定と例外を原文から特定する')], 'deferRetry')
        api('/deliveries/limited', dict(revision=deferred['revision'], useCaseIds=[REVIEW, RETRY]), 422)
        issue(deferred, [REVIEW], 'reviewOnly')
        issue(deferred, [SCHEDULE], 'scheduleOnly')
        opened = api('/reopen', dict(expectedRevision=deferred['revision'], idempotencyKey='reopen'))
        with mcp(binary, env, rid) as tool:
            resume = tool('resume', snapshotId=sid)
            check(resume['nextAction'] == 'repair_only' and resume['repairStatementIds'] == [retry['id']],
                  'Wrong repair target')
            lease = tool('claim_run', change=dict(expectedRevision=opened['revision'], idempotencyKey='repair'))
            patch = dict(case_row(refs, RETRY, repaired=True), id=retry['id'])
            timed('repair', tool, 'submit_draft', attemptId=lease['attemptId'],
                  draft=dict(expectedRevision=lease['workflow']['revision'], idempotencyKey='repair-save',
                             statements=[patch]))
        fixed = api('/workflow')
        revised = {r['id']: r for r in fixed['draft']['statements']}
        check(fixed['runId'] == rid and fixed['snapshotId'] == sid and revised.keys() == rows.keys() and
              [k for k in rows if rows[k] != revised[k]] == [retry['id']], 'Repair changed unrelated statements')
        retained = [d for d in deferred['review']['decisions'] if d['statementId'] != retry['id']]
        check(fixed['review']['decisions'] == retained and len(retained) == 5, 'Unrelated review reset')
        check(api('/generation')['units'] == initial['units'], 'Generation units changed on statement repair')
        api('/deliveries/limited', dict(revision=fixed['revision'], useCaseIds=[RETRY]), 422)
        final = decide(fixed, [confirmed(retry)], 'reviewRepair')
        issue(final, [RETRY], 'retryOnly')
        issue(final, list(CASES), 'revised')
        coverage = api('/coverage')
        check(coverage['limitedAllowed'] and not coverage['formalAllowed'] and not coverage['discoveryComplete']
              and initial['uncoveredCount'] > 0, 'Partial sample must not authorize a formal delivery')
        api('/export?kind=handoff&revision=' + str(final['revision']), expected=422)
        # A shared rule edit is NOT a local UC edit. Require re-review of the book.
        deferred_rule = decide(final, [dict(statementId=rule['id'], decision='deferred', reason='判定境界を明示',
                               nextOwner='調査者', nextAction='境界での処置を追記')], 'deferRule')
        reopened = api('/reopen', dict(expectedRevision=deferred_rule['revision'], idempotencyKey='reopen-rule'))
        with mcp(binary, env, rid) as tool:
            check(tool('resume', snapshotId=sid)['repairStatementIds'] == [rule['id']], 'Wrong BR target')
            lease = tool('claim_run', change=dict(expectedRevision=reopened['revision'], idempotencyKey='repair-rule'))
            patch = dict(rule, fields=dict(RULE, outcome=RULE['outcome'] + '投稿権限があればちょうど1分後は予約ではない。'))
            timed('repairSharedRule', tool, 'submit_draft', attemptId=lease['attemptId'],
                  draft=dict(expectedRevision=lease['workflow']['revision'], idempotencyKey='save-rule',
                             statements=[patch]))
        reset = api('/workflow')
        check(not reset.get('review') and not api('/coverage')['limitedAllowed'], 'Stale approval after rule change')
        api('/deliveries/limited', dict(revision=reset['revision'], useCaseIds=list(CASES)), 422)
        receipts = {r['sha256']: r for r in api('/deliveries')}
        check(len(receipts) == len(outputs), 'Unexpected receipt count')
        for name, (raw, record) in outputs.items():
            receipt = receipts[record['sha256']]
            check(receipt['revision'] == record['revision'] and receipt['mode'] == 'limited'
                  and api('/deliveries/' + receipt['deliveryId'] + '/download') == raw, 'Changed ZIP: ' + name)
            record['deliveryId'] = receipt['deliveryId']
    summary = dict(fixtureOnly=True, liveAgent=False, humanReviewMinutes=None, rollerExecuted=False,
                   sourcePins=PINS['roller'], scopeSha256=scope, sourceFiles=len(files),
                   sourceBytes=sum(len(t.encode()) for t in texts.values()), runId=rid, snapshotId=sid,
                   units=len(initial['units']), blockedUnits=initial['uncoveredCount'], ruleId=RULE_ID,
                   repairedCase=RETRY, retainedDecisions=len(retained), retainedAfterRuleChange=0, formalAllowed=False,
                   byteIdenticalRedownloads=len(outputs), seconds=times, packages={k: v[1] for k, v in outputs.items()})
    dest.mkdir(parents=True, exist_ok=False)
    for key, (raw, _) in outputs.items():
        (dest / (key + '.zip')).write_bytes(raw)
    write(dest / 'summary.json', summary)
    print(json.dumps(summary, ensure_ascii=False, indent=2))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('input', type=Path)
    parser.add_argument('output', type=Path)
    parser.add_argument('--bin', type=Path, default=HERE.parents[1] / 'server/target/debug/genzu')
    args = parser.parse_args()
    run(args.bin.resolve(), args.input / 'roller', args.output)
