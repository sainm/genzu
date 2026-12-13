"""Reviewer only. Do not put this file or its output in an author's workspace."""

BUSINESS = ['actors', 'workflow', 'rules', 'exceptions', 'preconditions', 'postconditions']
TECH = ['entry', 'processing', 'data', 'readSet', 'writeSet', 'transaction', 'failure', 'regression',
        'normalCondition', 'errorCondition', 'normalExpected', 'errorExpected']


def rule(key, label, fields, terms, *proofs):
    return dict(id=key, label=label, fields=fields, allOf=[s.split('|') for s in terms.split()],
                proofs=[dict(path=path, contains=term) for path, term in proofs])


EDIT = 'EntryEdit.java'
FORM = 'visit-add.component.ts'
OWNER = 'OwnerRestControllerV1.java'
CONFIG = 'application.properties'

RULES = {
    'roller': [
        rule('ui', '編集画面の公開操作を受け付ける', TECH, 'publish 公開|記事',
             ('EntryEdit.jsp', '!publish'), (EDIT, 'String publish()')),
        rule('deny', '書込み不可と対象欠落では保存処理に進まない', TECH + BUSINESS,
             '拒否|DENIED|権限 対象|記事|INPUT', (EDIT, 'writeDenied'), (EDIT, '!requireEntry()')),
        rule('pending', '書込み可でも公開権限がなければ承認待ちで保存', BUSINESS,
             '承認待|審査待|PENDING|保留 権限|許可|POST', (EDIT, 'WeblogPermission.POST'), (EDIT, 'PubStatus.PENDING')),
        rule('schedule', '現在時刻の一分後を厳密に超える時刻だけ予約', BUSINESS + TECH,
             '予約|SCHEDULED 1分|１分|一分|60秒|60,000 超|より後|より遅|後なら|>',
             (EDIT, 'pubTime.after('), (EDIT, 'RollerConstants.MIN_IN_MS'), (EDIT, 'PubStatus.SCHEDULED')),
        rule('now', '即時公開で時刻が未指定なら更新時刻を設定', BUSINESS + TECH,
             '未指定|指定なし|空|null|省略 更新時|updateTime|getUpdateTime|現在時',
             (EDIT, 'setPubTime(weblogEntry.getUpdateTime())')),
        rule('tags', '公開済みから予約に変えるとタグ集計の再計算を要求', TECH + BUSINESS,
             'タグ|集計|Aggregates 予約|SCHEDULED', (EDIT, 'entry.setRefreshAggregates(true)')),
        rule('write', '保存処理を物理テーブルまで追跡する', TECH, 'weblogentry 保存|更新|書き|登録',
             ('JPAWeblogEntryManagerImpl.java', 'this.strategy.store(entry)'), ('WeblogEntry.orm.xml', 'table name="weblogentry"')),
        rule('commit', 'JPA の確定と確定後の処理を区別', TECH, 'flush コミット|commit|確定',
             (EDIT, 'getWeblogger().flush()'), ('JPAPersistenceStrategy.java', 'getTransaction().commit()')),
        rule('notification', '公開時は Ping をキューへ、保留時は構成済みならメール通知', TECH + BUSINESS,
             'ping|Ping|PING メール|Mail|mail 設定|構成', (EDIT, 'queueApplicableAutoPings'), (EDIT, 'isMailConfigured()')),
        rule('failure', '保存失敗時、確定前のみ解放し画像を後始末', TECH,
             '画像|Images 解放|release|ロールバック|取消', (EDIT, '!entrySaved'), (EDIT, 'removeCreatedImages('))
    ],
    'petclinic': [
        rule('read', '画面でペットを取得し、続いて飼主を読み込む', BUSINESS + TECH,
             'ペット|動物|pet 飼い主|飼主|所有者|owner|Owner', (FORM, 'getPetById'), (FORM, 'getOwnerById')),
        rule('validation', '日付は必須、内容は空白不可で最大255字', BUSINESS,
             '必須 255 空白|ブランク', ('visit-form.ts', 'required(path.date)'), ('visit-form.ts', 'notBlank(path.description)'),
             ('visit-form.ts', 'maxLength(path.description, 255)')),
        rule('route', '汎用登録と区別し飼主・ペット配下へ POST', TECH,
             'POST owners pets visits', ('visit.service.ts', 'owners/${ownerId}/pets/${petId}/visits'),
             (OWNER, 'addVisitToOwner(')),
        rule('role', '権限注釈と既定で無効の認可設定を区別', BUSINESS + TECH,
             'OWNER_ADMIN 無効|false|オフ|OFF', (OWNER, 'roles.OWNER_ADMIN'), (CONFIG, 'petclinic.security.enable=false')),
        rule('identity', '登録に使う petId と URL の ownerId の扱いを区別', TECH,
             'petId ownerId 照合|使用しな|比較|検証|使わ|参照しな|利用しな|未使用',
             (OWNER, 'pet.setId(petId)'), (OWNER, 'addVisitToOwner(')),
        rule('tx', 'サービスのトランザクションで保存', TECH, 'saveVisit トランザクション|Transactional',
             ('ClinicServiceImpl.java', '@Transactional'), ('ClinicServiceImpl.java', 'visitRepository.save(visit)')),
        rule('write', '受診先・日付・内容を物理テーブルへ関連付ける', TECH, 'visits pet_id visit_date description',
             ('Visit.java', 'name = "visits"'), ('Visit.java', 'name = "pet_id"'), ('Visit.java', 'name = "visit_date"')),
        rule('profile', '既定の JPA と JDBC 選択時のキー取得を分離', TECH,
             'JPA|jpa JDBC|jdbc 採番|キー|Key|生成|ID', (CONFIG, 'h2,spring-data-jpa'),
             ('JdbcVisitRepositoryImpl.java', 'executeAndReturnKey')),
        rule('success', '201 と Location を返し飼主画面へ戻る', TECH + BUSINESS, '201|CREATED Location 飼主|飼い主|所有者|owners',
             (OWNER, 'headers.setLocation'), (OWNER, 'HttpStatus.CREATED'), (FORM, 'gotoOwnerDetail()')),
        rule('failure', 'HTTP 失敗時は再送出して画面側にエラーを保持', TECH + BUSINESS, 'エラー|失敗 表示|保持|設定|submitError',
             ('error.service.ts', 'return throwError(message)'), (FORM, 'this.submitError.set'))
    ]
}
