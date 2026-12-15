const ROOT='https://github.com/sainm/genzu-samples/blob/d38a623de7ee6dfa9e052cd9c8de5a34613c77fd/samples/shirube/';
const DOMAIN='shirube-domain/src/main/java/dev/genzu/shirube/change/';
const WEB='shirube-web/src/main/java/dev/genzu/shirube/web/change/';
const EVIDENCE={
 draft:['起案の保存条件',DOMAIN+'ChangeDraftService.java','L25-L38','変更の入力と対象章を確認して起案を保存する。'],
 noChange:['変更点がない場合',DOMAIN+'ChangeDraftService.java','L58-L61','変更がなければ NO_CHANGES として扱う。'],
 check:['章別チェック',DOMAIN+'ChangeCheckService.java','L23-L28','対象の変更に対するチェック結果を記録する。'],
 remed:['是正と再試験',DOMAIN+'ChangeRemediationService.java','L38-L52','是正結果だけでなく再試験を確認して指摘を解消する。'],
 review:['対象版のレビュー',DOMAIN+'ChangeReviewService.java','L14-L20','レビュー対象の版を照合する。'],
 ui:['公開確認画面','shirube-web/src/main/resources/templates/changes/publication.html','L14-L23','公開操作の入り口となる画面。'],
 route:['公開リクエスト',WEB+'ChangeReleaseController.java','L23-L26','公開リクエストをサービスへ渡す。'],
 svc:['判定から公開登録まで',DOMAIN+'ChangeReleaseService.java','L32-L42','対象をロックして判定し、条件成立時のみ公開を記録する。'],
 policy:['未解消の指摘は公開を止める',DOMAIN+'ReleasePolicy.java','L37-L41','CLOSED でない指摘は OPEN_FINDING と判定する。'],
 insert:['公開履歴への書き込み',DOMAIN+'ChangeRepository.java','L179-L185','公開可能な場合だけ change_release へ登録する。'],
 queries:['公開確認・履歴の参照',DOMAIN+'ChangeQueries.java','L21-L26','公開に必要な情報を読み取る。'],
 pending:['公開履歴の確認',DOMAIN+'ChangeRepository.java','L168-L170','対象変更の公開履歴を照会する。']
};
const BOOK=[
 {id:'UC-01',title:'設計変更を起案する',short:'変更起案',actor:'設計担当者',goal:'何を変更するか、後続の確認者が分かる状態にする。',intro:'変更理由と対象章をそろえ、レビュー前の起案として記録します。',flow:['対象の設計書と章を選ぶ','変更内容を入力する','変更差分を確認して起案を登録する'],rule:'対象章に差分がない場合は起案を進めない。',exception:'変更点がない場合は差分を見直してから再度起案する。',tech:'ChangeDraftService が対象の章と変更差分を確認し、起案の登録を行う。',test:'差分が空のケースと、対象章に差分があるケースを分けて確認する。',refs:['draft','noChange'],nodes:[['起案','draft'],['差分チェック','noChange']]},
 {id:'UC-02',title:'章別チェックと是正を行う',short:'チェック・是正',actor:'チェック担当者／設計担当者',goal:'不適合を見つけ、修正しただけで完了扱いにしない。',intro:'対象章ごとに確認し、不適合を是正と再試験で閉じます。',flow:['対象章のチェックを実施する','不適合に対する是正結果を残す','再試験結果を確認して指摘を閉じる'],rule:'修正だけでは指摘を閉じない。是正後の再試験を確認する。',exception:'再試験が未実施・不合格のままなら、未解消として次の確認へ残す。',tech:'ChangeCheckService がチェックを記録し、ChangeRemediationService が是正・再試験の状態を更新する。',test:'修正済み・再試験前と、再試験後を別の状態として確認する。',refs:['check','remed'],nodes:[['章別チェック','check'],['是正・再試験','remed']]},
 {id:'UC-03',title:'対象版をレビューする',short:'版別レビュー',actor:'レビュー担当者',goal:'承認した版と、実際に公開する版を取り違えない。',intro:'レビューは設計変更の版に対して行い、別版の結果を流用しません。',flow:['対象版と変更理由を確認する','版単位でレビュー結果を登録する','公開時に対象版の結果を確認する'],rule:'承認は版に紐づく。旧版の承認を新版の承認扱いにしない。',exception:'対象版が変更されたときは、改めて同じ版の結果を確認する。',tech:'ChangeReviewService が指定された版とレビュー対象を照合する。',test:'旧版の承認だけがある状態で、新版の公開条件が成立しないことを確認する。',refs:['review','svc'],nodes:[['レビュー対象','review'],['公開時の版確認','svc']]},
 {id:'UC-04',title:'設計書の公開を判定する',short:'公開可否の判定',actor:'公開担当者',goal:'条件を満たした版だけを公開する。',intro:'必須チェック・承認・是正の結果を、公開前に対象版で照合します。',flow:['公開対象の設計書と版を確認する','チェック・指摘・承認の結果を照合する','すべての条件を満たした場合のみ公開する'],rule:'必須チェックの合格と対象版の承認が必要です。任意チェックの指摘も、未解消なら公開できません。',exception:'修正だけでは完了しません。再試験に合格し、指摘が解消されてから改めて公開します。',tech:'Controller が版を受け取り、Service が対象をロックして判定を実施する。ReleasePolicy は未解消の指摘を OPEN_FINDING として返し、Service は拒否時に RELEASE_BLOCKED として公開履歴を登録しない。',test:'必須チェック合格＋対象版承認の状態で、任意チェックの指摘が未解消なら公開履歴が増えないことを確認する。',refs:['policy','svc','insert'],nodes:[['公開画面','ui'],['リクエスト受付','route'],['公開処理','svc'],['公開条件','policy'],['公開履歴','insert']]},
 {id:'UC-05',title:'公開履歴を追跡する',short:'公開履歴',actor:'維持保守担当者',goal:'どの版を公開したか参照し、レビュー中の版と区別する。',intro:'公開後の維持保守で、変更と公開の記録を追跡します。',flow:['変更を指定する','公開履歴を参照する','対象版を照合する'],rule:'公開履歴と、承認だけ済んだ版を混同しない。',exception:'履歴が取得できない場合は公開済みと断定しない。',tech:'ChangeQueries が対象の情報を集め、ChangeRepository が公開記録を照会する。',test:'同じ変更に対する未公開版と公開済み版が区別できることを確認する。',refs:['queries','pending'],nodes:[['公開情報','queries'],['履歴照会','pending']]}
];
const QUESTIONS=[
 {id:'R01',uc:3,type:'根拠で解決可能',title:'任意チェックの指摘も、公開を止めますか？',body:'初稿では必須チェックを中心に記載しています。判定コードはチェックの必須・任意ではなく、指摘が解消済みかを見ています。',detail:'任意チェックであっても指摘が未解消なら公開できません。',ref:'policy'},
 {id:'R02',uc:4,type:'ソース外の根拠が必要',title:'公開履歴から通知・配布先まで追えますか？',body:'固定ソースで確認できるのは公開履歴の登録までです。組織内通知や配布先は、この入力で裏付けられません。',detail:'実運用の配布規程または通知設定が必要です。',ref:'pending'}
];
