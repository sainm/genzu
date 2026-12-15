'use strict';

const specHome = (() => {
  const paths = [
    {id:'business',name:'業務仕様書',title:'公開可否の判断',desc:'公開担当者が、何を確認してから進むかを読み取れます。',nodes:[['01','公開する版を指定する','作業の流れ'],['02','未解消の指摘が残っていれば公開しない','業務上の判断'],['03','通知先・配布先は未確認とする','運用上の補足']]},
    {id:'detail',name:'詳細設計書',title:'公開ボタンの処理',desc:'画面で受け付けた操作がデータに反映される条件を記載します。',nodes:[['01','対象の変更と版を受け付ける','画面・入力'],['02','対象版の公開条件を確認する','イベント処理'],['03','条件を満たした場合に公開履歴を登録','DB処理']]},
    {id:'delivery',name:'引き渡し',title:'二冊を同じ範囲で渡す',desc:'章番号をそろえ、確認できない事項を残したまま引き渡せます。',nodes:[['01','業務仕様書を収録','Markdown／Excel'],['02','詳細設計書を収録','Markdown／Excel'],['03','対象、未確認事項、根拠を添付','納品内容']]}
  ];
  const initial = 'business';
  const arrow = '<svg viewBox="0 0 16 16" aria-hidden="true" fill="none"><path d="M3 8h9m-4-4 4 4-4 4" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>';
  const node = ([label,title,meta]) => '<li class="spec-home__node"><div class="spec-home__source"><span class="spec-home__kind">'+label+'</span><span class="spec-home__node-detail"><b>'+title+'</b><small>'+meta+'</small></span></div></li>';
  const render = () => `
    <section class="spec-home" aria-labelledby="spec-home-title">
      <div class="spec-home__desk">
        <div class="spec-home__entry">
          <h2 id="spec-home-title">ソースコードから<br>設計書を作成</h2>
          <p>既存システムの動きと実装を調べ、業務仕様書と詳細設計書をまとめて作成します。生成した設計書に必要な根拠を添えます。</p>
          <div class="spec-home__actions">
            ${act('ソースを選ぶ'+arrow,'start-import','primary spec-home__primary')}
            ${act('設計書の見本を開く','open-sample-book','secondary spec-home__sample')}
          </div>
          <dl class="spec-home__facts">
            <div><dt>入力方法</dt><dd>Git／SVN の URL、フォルダー、ZIP</dd></div>
            <div><dt>出力形式</dt><dd>Markdown・Excel</dd></div>
          </dl>
          <p class="spec-home__disclaimer">この原型では、Shirube の固定サンプルを使用します。任意のソースは送信・解析しません。</p>
        </div>
        <section class="spec-home__panel" aria-label="Shirube の設計書の記載例">
          <div class="spec-home__panel-head">
            <div><span>設計書の記載例</span><strong>Shirube</strong></div>
            <code title="サンプルの固定版">d38a623</code>
          </div>
          <div class="spec-home__tabs" role="tablist" aria-label="出力内容の見本">
            ${paths.map(({id,name}) => `<button type="button" role="tab" id="spec-tab-${id}" aria-controls="spec-path-${id}" aria-selected="${id===initial}" tabindex="${id===initial?0:-1}" data-spec-tab="${id}">${name}</button>`).join('')}
          </div>
          ${paths.map(({id,title,desc,nodes}) => `<div class="spec-home__trace" role="tabpanel" id="spec-path-${id}" aria-labelledby="spec-tab-${id}" tabindex="0"${id===initial?'':' hidden'}>
            <h3>${title}</h3>
            <p>${desc}</p>
            <ol>${nodes.map(node).join('')}</ol>
          </div>`).join('')}
        </section>
      </div>
      <div class="spec-home__outputs" aria-label="作成する成果物">
        <section aria-labelledby="spec-home-business">
          <h3 id="spec-home-business">業務仕様書</h3>
          <p>担当者が行う作業、判断条件、例外を整理します。</p>
        </section>
        <section aria-labelledby="spec-home-technical">
          <h3 id="spec-home-technical">詳細設計書</h3>
          <p>画面・処理・データのつながりと原文の根拠を示します。</p>
        </section>
      </div>
    </section>`;
  const tabFor = target => target instanceof Element ? target.closest('.spec-home [role="tab"][data-spec-tab]') : null;
  const select = (tab, moveFocus) => {
    const home = tab.closest('.spec-home');
    home.querySelectorAll('[data-spec-tab]').forEach(button => {
      const isSelected = button === tab;
      button.setAttribute('aria-selected', isSelected ? 'true' : 'false');
      button.tabIndex = isSelected ? 0 : -1;
      const panel = home.querySelector('#'+button.getAttribute('aria-controls'));
      if (panel) panel.hidden = !isSelected;
    });
    if (moveFocus) tab.focus();
  };
  document.addEventListener('click', event => {
    const tab = tabFor(event.target);
    if (tab) select(tab, false);
  });
  document.addEventListener('keydown', event => {
    const tab = tabFor(event.target);
    if (!tab || !['ArrowLeft','ArrowRight','Home','End'].includes(event.key)) return;
    const tabs = [...tab.parentElement.querySelectorAll('[data-spec-tab]')];
    const i = tabs.indexOf(tab);
    const next = event.key === 'Home' ? 0 : event.key === 'End' ? tabs.length - 1 :
      (i + (event.key === 'ArrowLeft' ? -1 : 1) + tabs.length) % tabs.length;
    event.preventDefault();
    select(tabs[next], true);
  });
  return render;
})();

function renderSpecLanding() { return specHome(); }
