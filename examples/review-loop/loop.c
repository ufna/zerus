// Zerus binds each reply to the recipient and request. The guest assigns
// meaning to the number and decides when to offer another review.
#include <stdint.h>

enum Event { INIT = 0, RECEIPT = 3, ACTION = 4, SNAPSHOT = 7, REPLY = 8 };
enum Status { WAITING, IDLE, BUSY, OFFLINE };
enum Review { NEW, PENDING, SUBMITTED, APPROVED, CHANGES, REFUSED, UNKNOWN, UNSUPPORTED };

typedef struct {
    uint32_t reviewer, producer;
    uint32_t first, second;
} Loop;

static uint32_t le32(const uint8_t *p) {
    return p[0] | (uint32_t)p[1] << 8 | (uint32_t)p[2] << 16 | (uint32_t)p[3] << 24;
}

static int restore(Loop *loop, const uint8_t *state) {
    loop->reviewer = state[2] - '0';
    loop->producer = state[3] - '0';
    loop->first = state[4] - '0';
    loop->second = state[5] - '0';
    return state[0] == '0' && state[1] == '1' &&
           loop->reviewer <= OFFLINE && loop->producer <= OFFLINE &&
           (loop->reviewer == WAITING) == (loop->producer == WAITING) &&
           loop->first <= UNSUPPORTED && loop->second <= UNSUPPORTED &&
           (loop->second == NEW || loop->first == CHANGES);
}

static int ready(const Loop *loop) {
    return loop->reviewer == IDLE && loop->producer == IDLE &&
           (loop->first == NEW || (loop->first == CHANGES && loop->second == NEW));
}

static int advance(Loop *loop, uint32_t event, uint32_t value, const uint8_t *tail) {
    uint32_t *round = loop->first == CHANGES ? &loop->second : &loop->first;
    switch (event) {
    case SNAPSHOT:
        loop->reviewer = tail[0];
        loop->producer = tail[1];
        return value == 2 && loop->reviewer >= IDLE && loop->reviewer <= OFFLINE &&
               loop->producer >= IDLE && loop->producer <= OFFLINE;
    case ACTION:
        if (value != 1 || !ready(loop))
            return 0;
        *round = PENDING;
        return 1;
    case RECEIPT:
        if (*round != PENDING || value < 1 || value > 3)
            return 0;
        *round = value == 1 ? SUBMITTED : value == 2 ? REFUSED : UNKNOWN;
        break;
    case REPLY:
        // A verified reply can arrive before the first post-delivery sample.
        if (*round != SUBMITTED || !value || value > 65535)
            return 0;
        *round = value == 1 ? APPROVED : value == 2 ? CHANGES : UNSUPPORTED;
        break;
    default:
        return 0;
    }
    // Both events require a fresh snapshot before a new action is possible.
    loop->reviewer = loop->producer = WAITING;
    return 1;
}

typedef struct {
    char *data;
    uint32_t length, capacity;
} Output;

// Only fixed strings and private state digits enter the JSON.
static void append(Output *out, const char *text) {
    for (; *text; ++text) {
        if (out->length < out->capacity)
            out->data[out->length] = *text;
        ++out->length;
    }
}

static void row(Output *out, const char *label, const char *value) {
    append(out, "{\"label\":\"");
    append(out, label);
    append(out, "\",\"value\":\"");
    append(out, value);
    append(out, "\"}");
}

static void view(Output *out, const Loop *loop, int page) {
    static const char *const statuses[] = {"Waiting", "Idle", "Busy", "Offline"};
    static const char *const reviews[] = {"Not requested", "Awaiting confirmation", "Awaiting reply",
        "Approved", "Changes requested", "Refused", "Unknown", "Unsupported reply"};
    append(out, "{\"title\":\"Review loop\",\"rows\":[");
    row(out, "Reviewer", statuses[loop->reviewer]);
    append(out, ",");
    row(out, "Producer", statuses[loop->producer]);
    append(out, ",");
    row(out, "First review", reviews[loop->first]);
    append(out, ",");
    row(out, "Second review", reviews[loop->second]);
    append(out, "],\"actions\":[");
    if (page && ready(loop)) {
        append(out, "{\"id\":1,\"label\":\"");
        append(out, loop->first == NEW ? "Request review" : "Request another review");
        append(out, "\"}");
    }
    append(out, "]}");
}

int zerus_step_v1(const uint8_t *input, uint32_t length, char *out, uint32_t capacity) {
    if (length < 16)
        return 0;
    uint32_t size = le32(input), event = le32(input + 4), value = le32(input + 8);
    Loop loop = {0};
    if (event == INIT) {
        if (length != 16 || size || value)
            return 0;
    } else if (size != 6 || length != 16 + size + (event == SNAPSHOT ? 2 : 0) ||
               !restore(&loop, input + 16) || !advance(&loop, event, value, input + 16 + size)) {
        return 0;
    }

    Output output = {out, 0, capacity};
    const char state[] = {'0', '1', '0' + loop.reviewer, '0' + loop.producer,
                          '0' + loop.first, '0' + loop.second, 0};
    append(&output, "{\"state\":\"");
    append(&output, state);
    append(&output, "\",\"wakeMs\":null,\"page\":");
    view(&output, &loop, 1);
    append(&output, ",\"tab\":");
    view(&output, &loop, 0);
    append(&output, ",\"intent\":");
    if (event == ACTION) {
        append(&output, "{\"kind\":\"send\",\"text\":\"Review the ");
        append(&output, loop.second == PENDING ? "revised" : "latest");
        append(&output, " commit. Use code 1 to approve or 2 to request changes.\"}");
    } else {
        append(&output, "null");
    }
    append(&output, "}");
    return output.length <= capacity ? (int)output.length : 0;
}
