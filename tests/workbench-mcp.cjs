// No model account needed. Run with Playwright installed and Chromium available.
const { chromium } = require('playwright');
const assert = require('node:assert/strict');
const { spawn } = require('node:child_process');
const { mkdtemp, mkdir, writeFile, unlink, rm } = require('node:fs/promises');
const { tmpdir } = require('node:os');
const path = require('node:path');
const { createInterface } = require('node:readline');
const { once } = require('node:events');

const root = path.resolve(__dirname, '..');
const binary = path.join(root, 'server/target/debug', process.platform === 'win32' ? 'genzu.exe' : 'genzu');
const api = '/api/v1/projects/workspace';

async function main() {
  const tmp = await mkdtemp(path.join(tmpdir(), 'genzu-workbench-'));
  const data = path.join(tmp, 'data');
  const env = { ...process.env, GENZU_DATA_DIR: data, GENZU_PORT: '0' };
  const groupA = path.join(tmp, 'legacy'), groupB = path.join(tmp, 'now');
  await mkdir(groupA); await mkdir(groupB);
  await writeFile(path.join(groupA, 'Order.java'), 'class Order {\r\n  // 出荷条件\r\n}\r\n');
  // A unique marker in an otherwise unsupported text encoding; no customer material.
  await writeFile(path.join(groupA, 'old.java'), Buffer.concat([Buffer.from([0x82, 0xa0]), Buffer.from('RULE_ONLY_IN_EXCLUDED')]));
  await writeFile(path.join(groupB, 'order.yml'), 'order: shipping\n');
  let server, agent, browser;
  try {
    server = spawn(binary, [], {cwd: root, env, stdio: ['ignore', 'pipe', 'inherit']});
    const log = createInterface({input: server.stdout});
    const [line] = await once(log, 'line');
    const url = line.replace('Genzu: ', '');
    assert.match(url, /^http:\/\/127\.0\.0\.1:\d+$/);
    browser = await chromium.launch({executablePath: process.env.CHROMIUM_BIN || undefined});
    const page = await browser.newPage();
    const pageErrors = [];
    page.on('pageerror', err => pageErrors.push(err.message));
    await page.goto(url);
    await page.locator('input[webkitdirectory]').setInputFiles(groupA);
    await page.getByText('1 件を準備中').waitFor();
    await page.getByLabel('ソース群 ID').fill('source-02');
    await page.locator('input[webkitdirectory]').setInputFiles(groupB);
    await page.getByText('2 件を準備中').waitFor();
    const saved = page.waitForResponse(r => r.url().endsWith(api + '/snapshots') && r.request().method() === 'POST' && r.ok());
    await page.getByRole('button', {name: '固定版として保存'}).click();
    const snap = await (await saved).json();
    assert.equal(snap.files.length, 2);
    assert.deepEqual(snap.excluded, [{sourceSetId: 'source-01', relativePath: 'legacy/old.java', reason: 'non_utf8_or_unreadable'}]);
    await page.getByText('索引対象外の資料 1 件').click();
    await page.getByText('source-01 / legacy/old.java', {exact: false}).waitFor();
    await page.getByLabel('調査対象').fill('出荷条件');
    const created = page.waitForResponse(r => r.url().endsWith(api + '/runs') && r.request().method() === 'POST' && r.ok());
    await page.getByRole('button', {name: 'Run を作成'}).click();
    const run = await (await created).json();
    assert.equal(run.input.snapshotId, snap.snapshotId);
    const runLink = await page.getByRole('link', {name: 'この Run のリンク'}).getAttribute('href');
    await page.goto(url + runLink);
    await page.getByRole('link', {name: 'この Run のリンク'}).waitFor();
    await page.getByLabel('検索語').fill('RULE_ONLY_IN_EXCLUDED');
    await page.getByRole('button', {name: '検索', exact: true}).click();
    await page.getByText('索引済みの資料内で該当 0 件 · 除外 1 件は未検索').waitFor();
    await page.getByLabel('原文ファイル').selectOption(snap.files[0].sourceId);
    await page.getByLabel('開始行').fill('2');
    await page.getByLabel('終了行').fill('2');
    const read = page.waitForResponse(r => r.url().endsWith('/read') && r.ok());
    await page.getByRole('button', {name: '原文を開く'}).click();
    const quoted = await (await read).json();
    await page.getByText('// 出荷条件', {exact: true}).waitFor();

    agent = spawn(binary, ['mcp'], {cwd: tmp, env, stdio: ['pipe', 'pipe', 'inherit']});
    const wire = createInterface({input: agent.stdout})[Symbol.asyncIterator]();
    let sequence = 0;
    async function rpc(method, params = {}, notification = false) {
      const id = ++sequence;
      const request = {jsonrpc: '2.0', method, params, ...(!notification && {id})};
      agent.stdin.write(JSON.stringify(request) + '\n');
      if (notification) return;
      const item = await wire.next();
      assert.equal(item.done, false);
      const reply = JSON.parse(item.value);
      assert.equal(reply.id, id);
      return reply;
    }
    const init = await rpc('initialize', {protocolVersion: '2025-11-25', capabilities: {}, clientInfo: {name: 'genzu-workbench-smoke', version: '1.0'}});
    assert.ok(init.result.capabilities.tools);
    await rpc('notifications/initialized', {}, true);
    const list = (await rpc('tools/list')).result.tools;
    assert.deepEqual(list.map(x => x.name).sort(), ['genzu_get_run', 'genzu_list_sources', 'genzu_read_source', 'genzu_search_source']);
    async function tool(name, args, err = false) {
      const response = await rpc('tools/call', {name, arguments: {runId: run.runId, ...args}});
      assert.ok(response.result, JSON.stringify(response));
      assert.equal(Boolean(response.result.isError), err);
      return response.result.structuredContent;
    }
    const info = await tool('genzu_get_run', {});
    assert.deepEqual(info.run, run);
    assert.equal(info.runPath, runLink);
    assert.equal(info.excludedCount, 1);
    const inventory = await tool('genzu_list_sources', {offset: 2});
    assert.deepEqual(inventory.items, [{status: 'excluded', file: snap.excluded[0]}]);
    assert.equal(inventory.nextOffset, null);
    const zero = (await tool('genzu_search_source', {query: 'RULE_ONLY_IN_EXCLUDED'})).search;
    assert.equal(zero.status, 'no_match');
    assert.equal(zero.excludedCount, 1);
    const locator = (await tool('genzu_search_source', {query: '出荷条件'})).search.hits[0];
    const args = {sourceId: locator.file.sourceId, startLine: locator.line, endLine: locator.line};
    assert.deepEqual((await tool('genzu_read_source', args)).evidence, quoted);
    assert.equal((await tool('genzu_get_run', {runId: '1'.repeat(64)}, true)).code, 'not_found');

    // Re-import different content: the existing Run must still resolve only the original source and hash.
    const next = await page.request.post(url + api + '/snapshots', {
      headers: {'X-Genzu-Local': '1'},
      data: {files: [{sourceSetId: 'new', relativePath: 'new.java', text: '出荷条件'}], excluded: []},
    });
    assert.ok(next.ok());
    const different = await next.json();
    assert.notEqual(different.snapshotId, snap.snapshotId);
    assert.equal((await tool('genzu_read_source', {...args, sourceId: different.files[0].sourceId}, true)).code, 'not_found');
    assert.deepEqual((await tool('genzu_read_source', args)).evidence, quoted);
    await unlink(path.join(data, 'workspace', 'blobs', locator.file.contentHash));
    assert.equal((await tool('genzu_search_source', {query: 'unique text'}, true)).code, 'source_unavailable');
    assert.deepEqual(pageErrors, []);
    console.log('Passed: real Chromium import of two folders, receipt persistence, deep link, and MCP JSON-RPC tools sharing the same Run, Snapshot and Evidence.');
  } finally {
    await browser?.close();
    for (const process of [agent, server]) {
      if (!process || process.exitCode !== null || process.signalCode !== null) continue;
      const exit = once(process, 'exit');
      process.kill();
      await exit;
    }
    await rm(tmp, {recursive: true, force: true});
  }
}
const timeout = setTimeout(() => { console.error('MCP/workbench test timed out'); process.exitCode = 1; process.exit(); }, 80_000);
main().catch(err => { console.error(err); process.exitCode = 1; }).finally(() => clearTimeout(timeout));
