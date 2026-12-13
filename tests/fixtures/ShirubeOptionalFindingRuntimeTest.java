package dev.genzu.shirube;

import dev.genzu.shirube.change.ChangeModel.Blocker;
import dev.genzu.shirube.change.ChangeModel.Check;
import dev.genzu.shirube.change.ChangeModel.FindingStatus;
import dev.genzu.shirube.change.ChangeQueries;
import java.util.List;
import java.util.Set;
import org.junit.jupiter.api.Test;
import org.springframework.beans.factory.annotation.Autowired;
import org.springframework.boot.test.autoconfigure.web.servlet.AutoConfigureMockMvc;
import org.springframework.boot.test.context.SpringBootTest;
import org.springframework.jdbc.core.JdbcTemplate;
import org.springframework.test.web.servlet.MockMvc;
import org.springframework.test.web.servlet.request.MockHttpServletRequestBuilder;

import static org.hamcrest.Matchers.containsString;
import static org.hamcrest.Matchers.not;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;
import static org.springframework.test.web.servlet.request.MockMvcRequestBuilders.get;
import static org.springframework.test.web.servlet.request.MockMvcRequestBuilders.post;
import static org.springframework.test.web.servlet.result.MockMvcResultMatchers.content;
import static org.springframework.test.web.servlet.result.MockMvcResultMatchers.flash;
import static org.springframework.test.web.servlet.result.MockMvcResultMatchers.redirectedUrl;
import static org.springframework.test.web.servlet.result.MockMvcResultMatchers.status;

@SpringBootTest
@AutoConfigureMockMvc
class ShirubeOptionalFindingRuntimeTest {
    private static final String CHANGE = "/changes/1";
    private static final String PUBLICATION = CHANGE + "/publication";

    @Autowired MockMvc mvc;
    @Autowired ChangeQueries queries;
    @Autowired JdbcTemplate db;

    // No enclosing test transaction: check the database after the actual requests commit or roll back.
    @Test
    void ucPub01EveryOptionalFindingMustCloseAndPublicationCannotBeDuplicated() throws Exception {
        var initial = workspace();
        assertEquals(2, initial.checks().size());
        assertTrue(initial.checks().stream().allMatch(Check::required));
        var left = initial.checks().get(0);
        var right = initial.checks().get(1);
        assertNotEquals(left.ruleId(), right.ruleId());

        // Apply the other seeded rule to one section as an additional, nonmandatory check.
        ok(at("/checks/plan").param("section", String.valueOf(left.sectionId()))
                .param("rule", String.valueOf(right.ruleId())).param("mandatory", "false"));
        ok(at("/checks/plan").param("section", String.valueOf(right.sectionId()))
                .param("rule", String.valueOf(left.ruleId())).param("mandatory", "false"));
        var optionalChecks = workspace().checks().stream().filter(c -> !c.required()).toList();
        assertEquals(2, optionalChecks.size());

        ok(at("/freeze"));
        execute(left.id(), "PASS");
        execute(right.id(), "PASS");
        ok(at("/review").param("decision", "APPROVED").param("reviewer", "版管理担当")
                .param("note", "現行の修訂を確認した"));
        assertEquals(List.of(), blockers());
        int releaseCount = releaseCount();
        assertEquals(0, releaseCount);

        for (var check : optionalChecks) {
            execute(check.id(), "FAIL");
        }
        var findings = workspace().findings();
        assertEquals(2, findings.size());
        assertEquals(Set.of(optionalChecks.get(0).id(), optionalChecks.get(1).id()),
                Set.of(findings.get(0).checkId(), findings.get(1).checkId()));
        assertTrue(findings.stream().allMatch(f -> f.status() == FindingStatus.OPEN));
        assertEquals(List.of("OPEN_FINDING", "OPEN_FINDING"), blockers());
        assertEquals(releaseCount, releaseCount());

        resolve(findings.get(0).id(), () -> assertEquals(2, blockers().size()));
        assertBlocked(findings.get(1).id(), releaseCount);
        resolve(findings.get(1).id(), () -> assertEquals(1, blockers().size()));
        assertTrue(workspace().findings().stream().allMatch(f -> f.status() == FindingStatus.CLOSED));
        assertEquals(List.of(), blockers());
        assertEquals(releaseCount, releaseCount());
        ok(publish());
        assertEquals(releaseCount + 1, releaseCount());
        assertEquals(1, db.queryForObject(
                "SELECT COUNT(*) FROM change_release WHERE change_id = 1 AND rev = 1", Integer.class));

        mvc.perform(publish()).andExpect(status().is3xxRedirection())
                .andExpect(redirectedUrl(PUBLICATION))
                .andExpect(flash().attribute("problemCode", "ALREADY_RELEASED"));
        assertEquals(releaseCount + 1, releaseCount());
    }

    private void resolve(long id, Runnable whileReady) throws Exception {
        String path = "/findings/" + id;
        ok(at(path + "/assign").param("assignee", "修正担当"));
        ok(at(path + "/fix").param("correction", "任意チェックの指摘を修正した"));
        assertTrue(workspace().findings().stream().anyMatch(f -> f.id() == id && f.status() == FindingStatus.READY));
        whileReady.run();
        ok(at(path + "/retest").param("result", "PASS").param("operator", "再確認担当")
                .param("evidence", "再試験の結果は正常だった"));
    }

    private ChangeQueries.Workspace workspace() {
        return queries.workspace(1, null);
    }

    private List<String> blockers() {
        return workspace().blockers().stream().map(Blocker::code).toList();
    }

    private int releaseCount() {
        return db.queryForObject("SELECT COUNT(*) FROM change_release", Integer.class);
    }

    private void assertBlocked(long finding, int expectedReleaseCount) throws Exception {
        // Policy's only blocker is OPEN_FINDING, not the POST's umbrella code or CHECK_FAILED.
        assertEquals(List.of("OPEN_FINDING"), blockers());
        String findingMessage = "未完了の指摘 #" + finding;
        mvc.perform(get(PUBLICATION)).andExpect(status().isOk())
                .andExpect(content().string(containsString(findingMessage)))
                .andExpect(content().string(not(containsString("合格していない必須チェック"))));
        mvc.perform(publish()).andExpect(status().is3xxRedirection())
                .andExpect(redirectedUrl(PUBLICATION))
                .andExpect(flash().attribute("problemCode", "RELEASE_BLOCKED"))
                .andExpect(flash().attribute("problem", containsString(findingMessage)))
                .andExpect(flash().attributeCount(2));
        assertEquals(expectedReleaseCount, releaseCount());
    }

    private MockHttpServletRequestBuilder publish() {
        return at("/publication").param("publisher", "公開担当");
    }

    private MockHttpServletRequestBuilder at(String suffix) {
        return post(CHANGE + suffix).param("rev", "1");
    }

    private void execute(long check, String result) throws Exception {
        ok(at("/checks/" + check + "/execute").param("result", result).param("operator", "確認担当")
                .param("evidence", "画面表示を確認した"));
    }

    private void ok(MockHttpServletRequestBuilder request) throws Exception {
        mvc.perform(request).andExpect(status().is3xxRedirection())
                .andExpect(flash().attributeExists("notice")).andExpect(flash().attributeCount(1));
    }
}
