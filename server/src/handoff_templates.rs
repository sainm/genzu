//! Japanese handoff layout definitions used by the workbook and authoring schema.
//! Never derive contract fields from prose or from a source filename.

use crate::{Error, Result};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Serialize)]
pub struct TemplateField {
    pub key: &'static str,
    pub label: &'static str,
    pub required: bool,
}
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateSection {
    pub section_id: &'static str,
    pub sheet: &'static str,
    pub fields: &'static [TemplateField],
}
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateProfile {
    pub profile_id: &'static str,
    pub label: &'static str,
    pub sections: &'static [TemplateSection],
}

macro_rules! fields {
    ($($key:ident : $label:literal $required:literal),* $(,)?) => {
        &[$(TemplateField { key: stringify!($key), label: $label, required: $required }),*]
    }
}
const IMAGES: TemplateSection = TemplateSection {
    section_id: "image",
    sheet: "画面イメージ",
    fields: fields![
        screenId:"画面 ID" true, screenName:"画面名" true,
        location:"レイアウト箇所" false, artifactRef:"画面・図の参照先" false
    ],
};
const IO: TemplateSection = TemplateSection {
    section_id: "io",
    sheet: "IO関連",
    fields: fields![
        screenId:"画面 ID" true, ioName:"入出力名" true, direction:"方向" true,
        dataType:"型・形式" false, source:"入力元" false, destination:"出力先" false
    ],
};
const ITEMS: TemplateSection = TemplateSection {
    section_id: "items",
    sheet: "画面項目",
    fields: fields![
        screenId:"画面 ID" true, itemId:"項目 ID" true, itemName:"項目名" true,
        control:"コントロール" false, dataType:"型" false, length:"桁数" false,
        necessity:"必須区分" false, defaultValue:"初期値" false, validation:"入力チェック" false
    ],
};
const EVENTS: TemplateSection = TemplateSection {
    section_id: "events",
    sheet: "イベント処理",
    fields: fields![
        screenId:"画面 ID" true, eventId:"イベント ID" true, trigger:"契機" true,
        condition:"条件" false, process:"処理" false, errorHandling:"例外・エラー" false,
        nextScreen:"遷移先" false
    ],
};
const SCREEN_DB: TemplateSection = TemplateSection {
    section_id: "db",
    sheet: "DB処理",
    fields: fields![
        screenId:"画面 ID" true, operationId:"処理 ID" true, tableName:"テーブル" true,
        operation:"操作" false, keyCondition:"検索・更新条件" false,
        transaction:"トランザクション" false, errorHandling:"例外" false
    ],
};

macro_rules! profile {
    ($id:literal, $label:literal, $sheet:literal, $fields:expr) => {
        TemplateProfile {
            profile_id: $id,
            label: $label,
            sections: &[TemplateSection {
                section_id: "main",
                sheet: $sheet,
                fields: $fields,
            }],
        }
    };
}

pub const PROFILES: &[TemplateProfile] = &[
    profile!(
        "book_overview",
        "設計書の業務概要",
        "業務概要",
        fields![
            purpose:"目的・対象範囲" true, actors:"担当と役割" true,
            workflow:"業務の流れ" true, rules:"判断条件" true, exceptions:"例外時の対応" true
        ]
    ),
    profile!(
        "technical_overview",
        "システム全体の構成",
        "システム概要",
        fields![
            architecture:"システム構成" true, components:"モジュールと責務" true,
            sharedServices:"共通処理・外部連携" true, boundaries:"稼働・確認の前提と境界" true
        ]
    ),
    profile!(
        "use_case",
        "業務・技術の対応",
        "ユースケース",
        fields![
            useCaseId:"ユースケース ID" true, title:"名称" true,
            businessBasis:"業務記述の根拠区分" true, actors:"担当と役割" true,
            preconditions:"開始条件" false, workflow:"業務の流れ" true, rules:"業務判断" true,
            postconditions:"完了条件・業務上の結果" false, exceptions:"例外時の対応" true,
            entry:"入口・入力" true, processing:"処理順・判定・分岐" true,
            data:"データ入出力・更新対象" true, transaction:"トランザクション・ロック" true,
            readSet:"参照先・抽出条件" false, writeSet:"更新先・更新条件" false,
            failure:"失敗時の応答・復旧" true,
            writeOutcome:"更新結果の確認区分" false, reconcileBy:"照合キー・版" false,
            reconcileAt:"更新結果の照合先" false, retryPolicy:"再実行方針" false,
            retryWhen:"再実行の条件・中止基準" false, regression:"保守時の回帰確認" true,
            normalCondition:"正常系の条件・操作" false, normalExpected:"正常系の期待結果" false,
            errorCondition:"異常系の条件・操作" false, errorExpected:"異常系の期待結果" false,
            boundaryCondition:"境界値の条件・操作" false, boundaryExpected:"境界値の期待結果" false,
            ruleIds:"共通ルール ID（カンマ区切り）" false
        ]
    ),
    TemplateProfile {
        profile_id: "business_rule",
        label: "業務規則・共通判断",
        sections: &[TemplateSection {
            section_id: "主処理",
            sheet: "業務規則",
            fields: fields![
                ruleId:"共通ルール ID" false,title:"ルール名" false,
                scope:"適用範囲" false,condition:"発動条件" false,
                outcome:"判断結果" false,exception:"例外" false
            ],
        }],
    },
    TemplateProfile {
        profile_id: "screen_spec",
        label: "画面詳細設計",
        sections: &[IMAGES, IO, ITEMS, EVENTS, SCREEN_DB],
    },
    profile!(
        "api_spec",
        "API 仕様書",
        "API仕様",
        fields![
            method:"HTTP メソッド" true, route:"パス" true, operationId:"操作 ID" false,
            auth:"認証・権限" false, request:"リクエスト" false, response:"レスポンス" false,
            statusCodes:"ステータスコード" false, errorHandling:"エラー仕様" false
        ]
    ),
    profile!(
        "database",
        "DB 定義書",
        "DB定義",
        fields![
            tableName:"テーブル" true, columnName:"列名" true, dataType:"データ型" true,
            length:"桁数・精度" false, nullability:"NULL 許容" false,
            key:"キー・制約" false, defaultValue:"既定値" false, index:"索引" false
        ]
    ),
    profile!(
        "screen_transition",
        "画面遷移",
        "画面遷移",
        fields![
            fromScreen:"遷移元画面" true, toScreen:"遷移先画面" true, trigger:"契機" false,
            condition:"遷移条件" false, parameter:"引渡し値" false
        ]
    ),
    profile!(
        "er",
        "ER 関係",
        "ER関係",
        fields![
            fromEntity:"起点エンティティ" true, toEntity:"接続先エンティティ" true,
            cardinality:"多重度" false, relationName:"関係名" false, joinKey:"対応キー" false
        ]
    ),
    profile!(
        "batch",
        "バッチ・ジョブ",
        "バッチジョブ",
        fields![
            jobId:"ジョブ ID" true, jobName:"ジョブ名" true, schedule:"起動時刻・条件" false,
            dependency:"先行ジョブ" false, input:"入力" false, output:"出力" false,
            retry:"再実行・復旧" false
        ]
    ),
    profile!(
        "report",
        "帳票定義",
        "帳票定義",
        fields![
            reportId:"帳票 ID" true, reportTitle:"帳票名" true, layout:"出力レイアウト" false,
            fields:"出力項目" false, format:"書式・媒体" false
        ]
    ),
    profile!(
        "interface",
        "外部 IF 定義",
        "外部IF定義",
        fields![
            interfaceId:"IF ID" true, partner:"相手先" true, direction:"方向" false,
            protocol:"伝送方式" false, format:"ファイル形式" false,
            encoding:"文字コード" false, layout:"レコード構成" false
        ]
    ),
];

pub fn select(profile: &str, section: &str) -> Option<TemplateSection> {
    if profile == "event_processing" {
        return Some(EVENTS);
    }
    let profile = match profile {
        "data_processing" => "database",
        "external_interface" => "interface",
        x => x,
    };
    let p = PROFILES.iter().find(|p| p.profile_id == profile)?;
    if profile != "screen_spec" {
        return p.sections.first().copied();
    }
    let section = match section {
        "画面イメージ" | "layout" => "image",
        "IO関連" => "io",
        "画面項目" | "fields" => "items",
        "イベント処理" | "event_processing" => "events",
        "DB処理" | "db_processing" => "db",
        x => x,
    };
    p.sections.iter().find(|s| s.section_id == section).copied()
}

pub fn is_screen(profile: &str) -> bool {
    matches!(profile, "screen_spec" | "event_processing")
}

pub fn validate(profile: &str, section: &str, fields: &BTreeMap<String, String>) -> Result<()> {
    let template = select(profile, section)
        .filter(|t| is_screen(profile) || t.section_id == section)
        .ok_or(Error::Invalid(
            "対象の設計書テンプレートに定義されたセクションがありません",
        ))?;
    if fields.iter().any(|(key, value)| {
        !template.fields.iter().any(|f| f.key == key)
            || value.len() > 2000
            || value
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    }) {
        return Err(Error::Invalid("設計書テンプレート項目名または値が不正です"));
    }
    Ok(())
}

/// Marker for a record authored with structured template fields. Legacy prose-only
/// rows remain readable and can still be carried into a workbook with blank cells.
pub fn missing_required(
    profile: &str,
    section: &str,
    fields: &BTreeMap<String, String>,
) -> Vec<&'static str> {
    select(profile, section)
        .into_iter()
        .flat_map(|s| s.fields)
        .filter(|f| f.required && fields.get(f.key).is_none_or(|v| v.trim().is_empty()))
        .map(|f| f.label)
        .collect()
}
