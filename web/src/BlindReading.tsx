export type Scenario = {
  id: string; label: string; business: string; technical: string;
  complete: boolean; located: number; passed: number; total: number;
};
type Reader = {
  reviewer: string; minutes: number; decisions: Record<string, { accepted: boolean; reason: string }>;
};
export type Reading = {
  business: Reader; technical: Reader; blindVerified: boolean; criticalErrors: number;
};
export const emptyReading: Reading = {
  business: { reviewer: '', minutes: 0, decisions: {} },
  technical: { reviewer: '', minutes: 0, decisions: {} },
  blindVerified: false,
  criticalErrors: 0,
};
export function ReadingResults({scenarios, value, onChange}: {
  scenarios: Scenario[]; value: Reading; onChange: (v: Reading) => void;
}) {
  return (
    <>
      <h4>別々の読者による確認</h4>
      <p>正解表を見せる前に、各読者が担当する一冊だけで回答します。照合担当者が回答と該当箇所をここに転記します。答えられない業務も除外しません。</p>
      {(['business', 'technical'] as const).map((side) => {
        const reader = value[side];
        const update = (patch: Partial<Reader>) => onChange({...value, [side]: {...reader, ...patch}});
        const title = side === 'business' ? '業務仕様書' : 'システム詳細設計書';
        return (
          <details key={side}>
            <summary>{title}のみ　{Object.values(reader.decisions).filter(d=>d.reason.trim()).length} / {scenarios.length} 回答</summary>
            <fieldset className="iv-form">
              <label>読者名（{title}）<input value={reader.reviewer} onChange={e=>update({reviewer:e.target.value})}/></label>
              <label>確認時間（分）<input type="number" min="1" value={reader.minutes || ''} onChange={e=>update({minutes:Number(e.target.value)})}/></label>
            </fieldset>
            {scenarios.map((s) => {
              const d = reader.decisions[s.id];
              return (
                <article key={s.id}>
                  <strong>{s.label}</strong>
                  <p>{s[side]}</p>
                  <div className="iv-form">
                    <label>この一冊で回答できたか
                      <select value={d ? String(d.accepted) : ''} onChange={e=>update({
                        decisions:{...reader.decisions,[s.id]:{accepted:e.target.value==='true',reason:d?.reason??''}},
                      })}>
                        <option value="" disabled>選択</option>
                        <option value="true">正しく回答できた</option>
                        <option value="false">不足・誤りがある</option>
                      </select>
                    </label>
                    <label>回答と該当箇所または不足理由
                      <input disabled={!d} value={d?.reason??''} onChange={e=>update({
                        decisions:{...reader.decisions,[s.id]:{...d,reason:e.target.value}},
                      })}/>
                    </label>
                  </div>
                </article>
              );
            })}
          </details>
        );
      })}
      <label>重大な誤り（件）<input type="number" min="0" value={value.criticalErrors}
        onChange={e=>onChange({...value,criticalErrors:Number(e.target.value)})} /></label>
      <label><input type="checkbox" checked={value.blindVerified}
        onChange={e=>onChange({...value,blindVerified:e.target.checked})} />
        Agent には固定資料だけを提示し、別々の読者が正解表を見ずに初回草案の一冊だけで回答した
      </label>
    </>
  );
}
