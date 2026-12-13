const paths = {
  overview:'M3 3h7v8H3zM14 3h7v5h-7zM3 15h7v6H3zM14 12h7v9h-7z',
  intake:'M12 3v12m-5-5 5 5 5-5M4 14v6h16v-6',
  profile:'M3 4h18v16H3zM3 9h18M9 9v11m4-7h4m-4 3h3',
  book:'M12 6c-3-2-6-2-10-1v14c4-1 7-1 10 1 3-2 6-2 10-1V5c-4-1-7-1-10 1v14',
  review:'M8 4H4v17h16V4h-4M8 2h8v5H8zM8 14l3 3 5-6',
  deliver:'M3 7l9-5 9 5v10l-9 5-9-5zM3 7l9 5 9-5M12 12v10M8 4l9 5',
  model:'M3 4h7v6H3zM14 15h7v6h-7zM10 7h8v5m-3-3 3 3 3-3M14 18H6v-5',
  graph:'M9 3h6v5H9zM2 16h6v5H2zM16 16h6v5h-6zM12 8v4M5 16v-4h14v4',
  structure:'M7 6l-6 6 6 6M17 6l6 6-6 6M14 3l-4 18',
  evidence:'M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0m-2 5 6 6M7 9h6m-6 3h3',
  agent:'M8 3v5m8-5v5M5 8h14v3a7 7 0 0 1-14 0zM12 18v4',
  repository:'M7 9a3 3 0 1 1 0-6 3 3 0 1 1 0 6m0 12a3 3 0 1 1 0-6 3 3 0 1 1 0 6m10-12a3 3 0 1 1 0-6 3 3 0 1 1 0 6M7 9v6m10-6c0 6-7 1-9 7',
  local:'M2 6V4h8l2 3h10v13H2zM2 10h20',
  archive:'M5 2h10l4 4v16H5zM10 3h2m0 3h2m-4 3h2m0 3h2m-4 3h4v3h-4z'
};
export function Icon({name}:{name:keyof typeof paths}){
  return <svg className="studio-icon" aria-hidden="true" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" strokeLinejoin="round"><path d={paths[name]}/></svg>;
}

const guides = {
  overview:['作業を再開するには、保存済みの案件を選びます。','同じシステムで版が変わった場合は、元の案件から以前の調査結果と見比べられます。'],
  intake:['ソースはこの端末に保存します。取り込むだけでは AI に送信されません。','固定版とは、取り込んだ時点の資料のコピーです。元のファイルは変更されません。作業の続きは「復元と引継ぎ」から開けます。'],
  profile:['必要な章は自動で提案されます。資料を絞る場合だけ範囲を変更します。','まず「取込除外」と「読取不能」の件数を確認します。分類未確定は、ファイルの用途を自動で判断できなかったものです。'],
  book:['連携先の AI に調査を依頼し、草案ができたらレビューに進みます。','同じ案件の改訂では、依頼前に「業務ロジックと変更の影響」から差分を確認し、調査計画に反映できます。途中で中断した場合は同じ調査（Run）を再開します。'],
  model:['業務の流れに沿って、判断条件や例外の記載漏れを探します。','気になる記述から原文を開き、内容が異なる場合はレビュー画面で修正します。'],
  graph:['気になる項目を選び、前後のつながりをたどります。','候補は未確認の関係です。矢印の両端を原文で照合してから、採否を判断します。'],
  structure:['処理の入口やデータの保存先をソースコードから探します。','構造を抽出し、名称で絞り込んで出典を開きます。実行時に決まる参照先や同名の候補は目視で確認します。'],
  review:['草案と原文を照合し、記述ごとに判断を残します。','根拠が足りない場合は保留とし、理由と次に確認する内容を記録します。判断が済んだら交付条件を確認します。'],
  deliver:['確認済みの範囲と残課題を確認して、引継ぎ用のファイルを作成します。','限定交付には対象範囲の制約があります。受領者に渡す前に、二冊のユースケース ID と残課題を確認してください。'],
  evidence:['ファイル名や業務用語で検索し、該当する原文を確認します。','引用範囲は最大 100 行です。前後の条件分岐も含めると、判断の根拠を後から確認できます。'],
  agent:['利用する AI ツールを一つ選び、接続を設定します。','Claude Code、Codex、Copilot のいずれかを使用します。ソースを外部の AI で扱えるか、組織の利用規程を確認してください。'],
} as const;
export function Guide({page}:{page:keyof typeof guides}){
  const [step,detail]=guides[page];
  return <details className="studio-guide" key={page}>
    <summary><Icon name={page}/><span>{step}</span><small>操作ガイド</small></summary>
    <p>{detail}</p>
  </details>;
}
