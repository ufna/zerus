package app.zerus.mobile

import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class SessionVisitTest {
    private val url = "zerus://open/v1.11111111-2222-4333-8444-555555555555.427bef25a56bf7bcfc7a6fd051f512cb.42.acba25512100f80b"
    private val machine = Machine("paired","local","example",true,serverAliases=setOf("peer"),
        machineId="22222222-2222-4333-8444-555555555555")
    private val target = Target("peer","codex/project/renamed","new-run","conversation","paired",
        sessionId="11111111-2222-4333-8444-555555555555")
    private val row = Session(target,"Example","codex","idle","project","",0,JSONObject())

    @Test fun resolvesOnlyOneExactConversation() {
        val link = SessionVisit.parse(url)!!
        assertSame(row, link.resolve(listOf(row), listOf(machine)))
        assertSame(row, SessionVisit.parse(url.substringBefore(".42."))!!.resolve(listOf(row), listOf(machine)))
        assertNull(link.resolve(listOf(row,row), listOf(machine)))
        for (m in listOf(machine.copy(online=false),machine.copy(machineId="other"),machine.copy(connectionId="other")))
            assertNull(link.resolve(listOf(row), listOf(m)))
        for (t in listOf(target.copy(conversation="cleared"),target.copy(sessionId="other"),target.copy(agentId="child"),target.copy(archiveId="archived")))
            assertNull(link.resolve(listOf(row.copy(target=t)),listOf(machine)))
    }
    @Test fun rejectsExtraDirectives() {
        for (suffix in listOf("?send=x","#fragment","/run","\n")) assertNull(SessionVisit.parse(url+suffix))
    }
}
