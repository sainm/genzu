// Real loopback/Rust + React review regression. Requires Playwright and Chromium.
const { chromium } = require('playwright');
const assert = require('node:assert/strict');
const { spawn } = require('node:child_process');
const { mkdtemp, readFile, rm } = require('node:fs/promises');
const { tmpdir } = require('node:os');
const path = require('node:path');
const { createInterface } = require('node:readline');
const { once } = require('node:events');

const root = path.resolve(__dirname, '..');
const project = '/api/v1/projects/workspace';
const binary = path.join(root, 'server/target/debug', process.platform === 'win32' ? 'genzu.exe' : 'genzu');

async function main() {
  const temp = await mkdtemp(path.join(tmpdir(), 'genzu-ui-review-'));
  let proc, browser;
  try {
    proc = spawn(binary, [], {
      cwd: root,
      env: { ...process.env, GENZU_PORT: '0', GENZU_DATA_DIR: temp },
      stdio: ['ignore', 'pipe', 'inherit'],
    });
    const [line] = await once(createInterface({ input: proc.stdout }), 'line');
    const base = line.replace('Genzu: ', '');
    assert.match(base, /^http:\/\/127\.0\.0\.1:\d+$/);
    async function api(route, body) {
      const res = await fetch(base + project + route, {
        headers: { 'X-Genzu-Local': '1', 'Content-Type': 'application/json' },
        ...(body ? { method: 'POST', body: JSON.stringify(body) } : {}),
      });
      const text = await res.text();
      assert.ok(res.ok, `${route}: ${res.status} ${text}`);
      return JSON.parse(text);
    }
    const snap = await api('/snapshots', {
      files: [{ sourceSetId: 'impl', relativePath: 'Order.java', text: '// 出荷済みの注文は再送しない\n' }],
      excluded: [{ sourceSetId: 'docs', relativePath: '業務仕様.xls', reason: 'unsupported' }],
    });
    const run = await api('/runs', { snapshotId: snap.snapshotId, target: '出荷注文', idempotencyKey: 'test-review-ui' });
    const workflowPath = `/runs/${run.runId}/workflow`;
    browser = await chromium.launch({ executablePath: process.env.CHROMIUM_BIN || undefined });
    const page = await browser.newPage();
    page.setDefaultTimeout(9000);
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    await page.goto(`${base}/?run=${run.runId}#review`);
    const review = page.locator('#review');
    await review.getByRole('button', { name: '手入力で草案を作成' }).click();

    const first = review.getByRole('group', { name: '記述 1', exact: true });
    await first.getByLabel('記述本文').fill('出荷済みの注文は再送しない');
    await first.getByLabel('記述の状態').selectOption('observed');
    await review.getByRole('button', { name: '草案を保存' }).click();
    await review.getByRole('alert').filter({ hasText: '原文の根拠を添えて' }).waitFor();
    await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'原文と根拠',exact:true}).click();
    await page.getByText('ファイルを指定して開く',{exact:true}).click();
    await page.getByLabel('原文ファイル').selectOption(snap.files[0].sourceId);
    await page.getByRole('button', { name: '原文を開く' }).click();
    await page.getByRole('navigation',{name:'ワークフロー'}).getByRole('link',{name:'証拠・文書レビュー',exact:true}).click();
    await first.getByRole('button', { name: '表示中の原文を根拠に追加' }).click();
    await review.getByRole('button', { name: '記述を追加' }).click();

    const second = review.getByRole('group', { name: '記述 2', exact: true });
    await second.getByLabel('記述本文').fill('出荷済み注文の保管期限');
    await second.getByLabel('記述の状態').selectOption('unresolved');
    await second.getByLabel('判定の理由').fill('業務仕様が索引対象外で原文照合できない');
    await review.getByRole('button', { name: '草案を保存' }).click();
    await review.getByText('保存済みの草案', { exact: true }).waitFor();
    await review.getByRole('button', { name: '照合を開始' }).click();
    assert.ok(await review.getByRole('button', { name: '交付 ZIP' }).isDisabled());

    const choice1 = review.getByRole('group', { name: '記述 1 の人による処置' });
    await choice1.getByRole('combobox').selectOption('confirmed');
    const choice2 = review.getByRole('group', { name: '記述 2 の人による処置' });
    assert.ok(await choice2.locator('option[value=confirmed]').evaluate(option => option.disabled));
    await choice2.getByRole('combobox').selectOption('deferred');
    await choice2.getByLabel('処置の理由').fill('原文未取込');
    await choice2.getByLabel('次担当').fill('運用担当');
    await choice2.getByLabel('次の確認').fill('業務仕様書で保管期限を照合する');
    await review.getByLabel('確認者名').fill('確認担当');
    await review.getByRole('checkbox', { name: '原文と留保の内容を照合しました。' }).check();
    await review.getByRole('button', { name: '照合結果を保存' }).click();
    await review.getByText('保存済みの確認者：確認担当').waitFor();
    await page.reload();
    await review.getByText('次担当：運用担当', { exact: true }).waitFor();

    const dlPromise = page.waitForEvent('download');
    await review.getByRole('button', { name: '交付 ZIP' }).click();
    const dl = await dlPromise;
    const zip = await readFile(await dl.path());
    assert.equal(zip.subarray(0, 4).toString('hex'), '504b0304');
    assert.match(dl.suggestedFilename(), /^genzu-handoff-.*\.zip$/);
    const saved = await api(workflowPath);
    assert.equal(saved.state, 'reviewed');
    assert.equal(saved.draft.statements[0].sourceRefs.length, 1);

    await review.getByText('改訂操作', { exact: true }).click();
    await review.getByRole('checkbox', { name: '現在の照合結果は履歴として残し、新しい草案を作る' }).check();
    await review.getByRole('button', { name: '改訂を開始' }).click();
    await first.getByLabel('記述本文').waitFor();
    assert.equal(await first.getByLabel('記述本文').inputValue(), '出荷済みの注文は再送しない');
    assert.equal((await api(workflowPath)).state, 'scope_frozen');
    await review.getByText('過去の改訂を開く', { exact: true }).click();
    await review.getByLabel('過去の改訂番号').fill(String(saved.revision));
    await review.getByRole('button', { name: '履歴を表示' }).click();
    const historic = review.getByLabel('保存済み改訂');
    await historic.getByText('確認者：確認担当', { exact: true }).waitFor();
    const historicalDl = page.waitForEvent('download');
    await historic.getByRole('button', { name: '履歴の交付 ZIP' }).click();
    const oldZip = await readFile(await (await historicalDl).path());
    assert.deepEqual(oldZip, zip, 'an unchanged historical revision should export identical bytes');
    assert.equal(await first.getByLabel('記述本文').inputValue(), '出荷済みの注文は再送しない', 'viewing history must not replace the live editor');
    assert.deepEqual(errors, []);
    console.log('Passed: Chromium evidence-backed human draft, per-statement review, gated ZIP, re-open, historical read and stable export.');
  } finally {
    await browser?.close();
    if (proc && proc.exitCode === null && proc.signalCode === null) {
      const exit = once(proc, 'exit'); proc.kill(); await exit;
    }
    await rm(temp, { recursive: true, force: true });
  }
}

const watchdog = setTimeout(() => { console.error('Review workbench timed out.'); process.exit(1); }, 70_000);
main().catch(error => { console.error(error); process.exitCode = 1; }).finally(() => clearTimeout(watchdog));
