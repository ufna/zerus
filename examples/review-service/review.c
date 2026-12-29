// Zerus owns both destinations and all confirmations. This guest decides
// when to offer a review and what the reviewer should check.
#include <stdint.h>

enum Event { INIT, OBSERVE, WAKE, RECEIPT, ACTION, FOLLOW };
enum Status { UNSEEN, IDLE, BUSY, OFFLINE };
enum Phase { READY, PENDING, ACCEPTED, REFUSED, UNKNOWN };
enum Action { PREPARE_SESSION = 1, PREPARE_MESSAGE };

static uint32_t le32(const uint8_t *p) {
    return p[0] | (uint32_t)p[1] << 8 | (uint32_t)p[2] << 16 | (uint32_t)p[3] << 24;
}

int zerus_step_v1(const uint8_t *input, uint32_t length, char *out, uint32_t capacity) {
    if (length < 16 || le32(input) != length - 16)
        return 0;
    uint32_t event = le32(input + 4), value = le32(input + 8);
    uint32_t following = 0, status = UNSEEN, phase = READY;
    if (event != INIT) {
        if (length != 20 || input[16] != '1')
            return 0;
        following = input[17] - '0';
        status = input[18] - '0';
        phase = input[19] - '0';
        if (following > 1 || status > OFFLINE || phase > UNKNOWN)
            return 0;
    }

    switch (event) {
    case INIT:
        if (length != 16 || value)
            return 0;
        break;
    case OBSERVE:
    case FOLLOW:
        if (value < IDLE || value > OFFLINE || phase == PENDING)
            return 0;
        // Only the first status from the created session unlocks the message.
        // Fresh snapshots after a restart must preserve its outcome.
        if (event == FOLLOW && !following && phase == ACCEPTED) {
            following = 1;
            phase = READY;
        }
        if ((event == FOLLOW) != following)
            return 0;
        status = value;
        break;
    case ACTION:
        if (phase != READY || status != IDLE ||
            value != (following ? PREPARE_MESSAGE : PREPARE_SESSION))
            return 0;
        phase = PENDING;
        status = UNSEEN;
        break;
    case RECEIPT:
        if (phase != PENDING || value < 1 || value > 3)
            return 0;
        phase = value == 1 ? ACCEPTED : value == 2 ? REFUSED : UNKNOWN;
        break;
    case WAKE:
        if (value)
            return 0;
        break;
    default:
        return 0;
    }

    static const char *const statuses[] = {"Waiting", "Idle", "Busy", "Offline"};
    static const char *const phases[] = {"Ready", "Awaiting review", "Accepted", "Refused", "Unknown"};
    const char state[] = {'1', '0' + following, '0' + status, '0' + phase, 0};
    const char *session = following ? "Created session" : "Selected session";
    const char *effect = following ? "Message" : "Launch";
    const char *action = following ? "{\"id\":2,\"label\":\"Prepare message\"}"
                                   : "{\"id\":1,\"label\":\"Prepare session\"}";
    const char *intent = following
        ? "{\"kind\":\"send\",\"text\":\"Review the latest commit for regressions and report your findings here.\"}"
        : "{\"kind\":\"start\",\"text\":\"Open a blank Codex session for code review.\"}";
    const char *const parts[] = {
        "{\"state\":\"", state, "\",\"wakeMs\":null,"
        "\"page\":{\"title\":\"Code review\",\"rows\":[{\"label\":\"",
        session, "\",\"value\":\"", statuses[status], "\"},{\"label\":\"",
        effect, "\",\"value\":\"", phases[phase], "\"}],\"actions\":[",
        phase == READY && status == IDLE ? action : "",
        "]},\"tab\":{\"title\":\"Code review\",\"rows\":[{\"label\":\"",
        session, "\",\"value\":\"", statuses[status], "\"},{\"label\":\"",
        effect, "\",\"value\":\"", phases[phase], "\"}],\"actions\":[]},\"intent\":",
        event == ACTION ? intent : "null", "}",
    };
    uint32_t n = 0;
    for (unsigned i = 0; i < sizeof(parts) / sizeof(parts[0]); ++i) {
        for (const char *p = parts[i]; *p; ++p) {
            if (n == capacity)
                return 0;
            out[n++] = *p;
        }
    }
    return (int)n;
}
