// A two-digit state holds the latest observation and the proposal's outcome.
// The host chooses the folder, account and tag. This module has no imports.
#include <stdint.h>

enum Event { INIT, OBSERVE, WAKE, RECEIPT, ACTION, FOLLOW };
enum Status { UNSEEN, IDLE, BUSY, OFFLINE };
enum Phase { READY, PENDING, ACCEPTED, REFUSED, UNKNOWN, FOLLOWING };

static uint32_t le32(const uint8_t *p) {
    return p[0] | (uint32_t)p[1] << 8 | (uint32_t)p[2] << 16 | (uint32_t)p[3] << 24;
}

static int can_prepare(uint32_t status, uint32_t phase) {
    return status == IDLE && (phase == READY || phase == REFUSED);
}

int zerus_step_v1(const uint8_t *input, uint32_t length, char *out, uint32_t capacity) {
    if (length < 16 || le32(input) != length - 16)
        return 0;
    uint32_t event = le32(input + 4), value = le32(input + 8);
    uint32_t status = UNSEEN, phase = READY;
    if (event != INIT) {
        if (length != 18)
            return 0;
        status = input[16] - '0';
        phase = input[17] - '0';
        if (status > OFFLINE || phase > FOLLOWING || (phase == FOLLOWING && status == UNSEEN))
            return 0;
    }

    switch (event) {
    case INIT:
        if (length != 16 || value)
            return 0;
        break;
    case OBSERVE:
        if (phase == FOLLOWING || value < IDLE || value > OFFLINE)
            return 0;
        status = value;
        break;
    case FOLLOW:
        // Only the host can move observation to the confirmed new session.
        if ((phase != ACCEPTED && phase != FOLLOWING) || value < IDLE || value > OFFLINE)
            return 0;
        phase = FOLLOWING;
        status = value;
        break;
    case WAKE:
        break;
    case ACTION:
        if (value != 1 || !can_prepare(status, phase))
            return 0;
        phase = PENDING;
        break;
    case RECEIPT:
        if (phase != PENDING || value < 1 || value > 3)
            return 0;
        phase = value == 1 ? ACCEPTED : value == 2 ? REFUSED : UNKNOWN;
        status = UNSEEN; // Require a fresh idle observation after a refusal.
        break;
    default:
        return 0;
    }

    // Only fixed, JSON-safe strings and validated decimal digits enter the views.
    static const char *const statuses[] = {"Waiting", "Idle", "Busy", "Offline"};
    static const char *const phases[] = {"Ready", "Awaiting review", "Accepted",
                                         "Refused", "Unknown", "Following"};
    const int following = phase == FOLLOWING;
    const char state[] = {'0' + status, '0' + phase, 0};
    const char *const parts[] = {
        "{\"state\":\"", state, "\",\"wakeMs\":null,"
        "\"page\":{\"title\":\"Session starter\",\"rows\":[{\"label\":\"",
        following ? "Created session" : "Selected session",
        "\",\"value\":\"", statuses[status], "\"},{\"label\":\"",
        following ? "Read-only" : "Blank Codex session", "\",\"value\":\"", phases[phase],
        "\"}],\"actions\":[",
        can_prepare(status, phase) ? "{\"id\":1,\"label\":\"Prepare session\"}" : "",
        "]},\"tab\":{\"title\":\"Session starter\",\"rows\":[{\"label\":\"",
        following ? "Read-only" : "Request", "\",\"value\":\"", phases[phase],
        following ? "\"},{\"label\":\"Created session\",\"value\":\"" : "",
        following ? statuses[status] : "", "\"}],\"actions\":[]},\"intent\":",
        event == ACTION ? "{\"kind\":\"start\",\"text\":\"Open a blank Codex session for a second opinion.\"}"
                        : "null",
        "}",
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
