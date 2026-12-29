// No imports or session handles. Only a host-marked working turn can
// offer the action. Its receipt and the next observation are independent.
#include <stdint.h>

enum Event { INIT, OBSERVE, WAKE, RECEIPT, ACTION, INTERRUPTIBLE = 6 };
enum Status { UNSEEN, IDLE, BUSY, OFFLINE };
enum Phase { NONE, PENDING, SUBMITTED, REFUSED, UNKNOWN };

static uint32_t le32(const uint8_t *p) {
    return p[0] | (uint32_t)p[1] << 8 | (uint32_t)p[2] << 16 | (uint32_t)p[3] << 24;
}

int zerus_step_v1(const uint8_t *input, uint32_t length, char *out, uint32_t capacity) {
    if (length < 16 || le32(input) != length - 16)
        return 0;
    uint32_t event = le32(input + 4), value = le32(input + 8);
    uint32_t eligible = 0, status = UNSEEN, phase = NONE;
    if (event != INIT) {
        if (length != 20 || input[16] != '1')
            return 0;
        eligible = input[17] - '0';
        status = input[18] - '0';
        phase = input[19] - '0';
        if (eligible > 1 || status > OFFLINE || phase > UNKNOWN ||
            (eligible && (status != BUSY || phase == UNKNOWN || phase == PENDING)))
            return 0;
    }

    switch (event) {
    case INIT:
        if (length != 16 || value)
            return 0;
        break;
    case OBSERVE:
    case INTERRUPTIBLE:
        if (value < IDLE || value > OFFLINE || phase == PENDING ||
            (event == INTERRUPTIBLE && value != BUSY))
            return 0;
        status = value;
        eligible = event == INTERRUPTIBLE && phase != UNKNOWN;
        break;
    case ACTION:
        if (!eligible || value != 1)
            return 0;
        eligible = 0;
        phase = PENDING;
        break;
    case RECEIPT:
        if (phase != PENDING || value < 1 || value > 3)
            return 0;
        phase = value == 1 ? SUBMITTED : value == 2 ? REFUSED : UNKNOWN;
        status = UNSEEN;
        break;
    case WAKE:
        if (value)
            return 0;
        break;
    default:
        return 0;
    }

    static const char *const statuses[] = {"Waiting", "Idle", "Busy", "Offline"};
    static const char *const phases[] = {"None", "Awaiting review", "Submitted", "Refused", "Unknown"};
    const char state[] = {'1', '0' + eligible, '0' + status, '0' + phase, 0};
    const char *const parts[] = {
        "{\"state\":\"", state, "\",\"wakeMs\":null,"
        "\"page\":{\"title\":\"Turn control\",\"rows\":[{\"label\":\"Session\",\"value\":\"",
        statuses[status], "\"},{\"label\":\"Interruption\",\"value\":\"", phases[phase],
        "\"}],\"actions\":[",
        eligible ? "{\"id\":1,\"label\":\"Prepare interruption\"}" : "",
        "]},\"tab\":{\"title\":\"Turn control\",\"rows\":[{\"label\":\"Session\",\"value\":\"",
        statuses[status], "\"},{\"label\":\"Interruption\",\"value\":\"", phases[phase],
        "\"}],\"actions\":[]},\"intent\":",
        event == ACTION ? "{\"kind\":\"interrupt\",\"text\":\"Interrupt the current turn to revise the request.\"}"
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
