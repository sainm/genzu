'use strict';
// Display-only excerpts, verified against the pinned GitHub sample. Indentation is relative to the excerpt.
const SOURCE_EXCERPTS={
 policy:[[37,'for (Finding finding : findings) {'],[38,'    if (finding.status() != FindingStatus.CLOSED) {',true],[39,'        blockers.add(new Blocker("OPEN_FINDING", "未完了の指摘 #" + finding.id()));',true],[40,'    }'],[41,'}']],
 pending:[[168,'Optional<Release> release(long change, int rev) {'],[169,'    return first("SELECT * FROM change_release WHERE change_id = ? AND rev = ?", this::releaseRow, change, rev);',true],[170,'}']]
};
