package app.zerus.mobile

import java.security.MessageDigest

/** Only a fresh paired catalog can supply a launch target. Android history
 * cursors are not desktop journal sequence numbers, so open the conversation. */
internal class SessionVisit private constructor(private val session: String, private val fingerprint: String) {
    companion object {
        private val grammar = Regex("""zerus://open/v1\.([a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12})\.([a-f0-9]{32})(?:\.([1-9][0-9]{0,15})\.[a-f0-9]{16})?""")
        fun parse(uri: String): SessionVisit? {
            if (uri.length > 128) return null
            val (_, session, hash, position) = grammar.matchEntire(uri)?.groupValues ?: return null
            if (session.all { it == '0' || it == '-' } || (position.toLongOrNull() ?: 0L) > 9007199254740991L) return null
            return SessionVisit(session, hash)
        }
    }

    fun resolve(sessions: List<Session>, machines: List<Machine>): Session? =
        sessions.asSequence().filter { item ->
            val t = item.target
            if (t.sessionId != session || t.archiveId.isNotBlank() || t.agentId.isNotBlank() ||
                t.computerId.isBlank() || t.conversation.isBlank() || '\u0000' in t.conversation) return@filter false
            val machine = machines.singleOrNull { it.connectionId == t.connectionId &&
                (it.id == t.computerId || t.computerId in it.serverAliases) } ?: return@filter false
            if (!machine.online || machine.lastKnown || machine.machineId.isBlank()) return@filter false
            val data = listOf(machine.machineId, session, t.conversation).joinToString("\u0000")
            val digest = MessageDigest.getInstance("SHA-256").digest(data.toByteArray(Charsets.UTF_8))
            digest.take(16).joinToString("") { "%02x".format(it) } == fingerprint
        }.singleOrNull()
}
