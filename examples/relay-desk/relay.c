// The installation chooses two sessions. The guest owns their roles, the
// result of each attempt and the operator's final decision.
#include <stdint.h>

enum Event { INIT = 0, RECEIPT = 3, ACTION = 4, SNAPSHOT = 7 };
enum Status { WAITING, IDLE, BUSY, OFFLINE };
enum Attempt { NONE, PENDING, SUBMITTED, REFUSED, UNKNOWN };
enum Decision { OPEN, PASSED, CHANGES };
enum Action { HANDOFF = 1, PASS, REQUEST_CHANGES };

typedef struct {
    uint32_t reviewer, producer;
    uint32_t first, second, decision;
} Desk;

static uint32_t le32(const uint8_t *p) {
    return p[0] | (uint32_t)p[1] << 8 | (uint32_t)p[2] << 16 | (uint32_t)p[3] << 24;
}

static uint32_t latest(const Desk *d) {
    return d->second == NONE ? d->first : d->second;
}

// Each field occupies one hex digit. Only a refusal permits a second attempt.
static int restore(Desk *d, const uint8_t *state) {
    d->reviewer = state[1] - '0';
    d->producer = state[2] - '0';
    d->first = state[3] - '0';
    d->second = state[4] - '0';
    d->decision = state[5] - '0';
    return state[0] == '1' && d->reviewer <= OFFLINE && d->producer <= OFFLINE &&
           (d->reviewer == WAITING) == (d->producer == WAITING) &&
           d->first <= UNKNOWN && d->second <= UNKNOWN &&
           (d->second == NONE || d->first == REFUSED) && d->decision <= CHANGES &&
           (d->decision == OPEN || latest(d) == SUBMITTED);
}

static int can_handoff(const Desk *d) {
    return d->reviewer == IDLE && d->producer == IDLE && d->second == NONE &&
           (d->first == NONE || d->first == REFUSED);
}

static int can_decide(const Desk *d) {
    return d->reviewer == IDLE && d->producer == IDLE && d->decision == OPEN &&
           latest(d) == SUBMITTED;
}

typedef struct {
    char *data;
    uint32_t length, capacity;
} Output;

// Every fragment comes from the fixed labels below or validated digits.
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

static void view(Output *out, const Desk *d, int page) {
    static const char *const status[] = {"Waiting", "Idle", "Busy", "Offline"};
    static const char *const attempt[] = {"None", "Awaiting review", "Submitted", "Refused", "Unknown"};
    static const char *const decision[] = {"Waiting", "Passed", "Changes requested"};
    append(out, "{\"title\":\"Relay desk\",\"rows\":[");
    row(out, "Reviewer", status[d->reviewer]);
    append(out, ",");
    row(out, "Producer", status[d->producer]);
    append(out, ",");
    row(out, "Handoff", d->first == NONE ? "Waiting" : "Accepted");
    append(out, ",");
    row(out, "Attempt 1", attempt[d->first]);
    append(out, ",");
    row(out, "Attempt 2", attempt[d->second]);
    append(out, ",");
    row(out, "Decision", decision[d->decision]);
    append(out, "],\"actions\":[");
    if (page && can_handoff(d))
        append(out, "{\"id\":1,\"label\":\"Accept handoff\"}");
    if (page && can_decide(d))
        append(out, "{\"id\":2,\"label\":\"Pass review\"},"
                    "{\"id\":3,\"label\":\"Request changes\"}");
    append(out, "]}");
}

int zerus_step_v1(const uint8_t *input, uint32_t length, char *out, uint32_t capacity) {
    if (length < 16)
        return 0;
    uint32_t size = le32(input), event = le32(input + 4), value = le32(input + 8);
    Desk d = {0};
    if (event == INIT) {
        if (length != 16 || size || value)
            return 0;
    } else if (size != 6 || length != 16 + size + (event == SNAPSHOT ? 2 : 0) ||
               !restore(&d, input + 16)) {
        return 0;
    }

    switch (event) {
    case INIT:
        break;
    case SNAPSHOT:
        // A fresh pair replaces the previous sample, even after a cursor gap.
        // Activity alone never records a successful handoff or review.
        d.reviewer = input[16 + size];
        d.producer = input[17 + size];
        if (value != 2 || d.reviewer < IDLE || d.reviewer > OFFLINE ||
            d.producer < IDLE || d.producer > OFFLINE)
            return 0;
        break;
    case ACTION:
        if (value == HANDOFF && can_handoff(&d)) {
            if (d.first == NONE)
                d.first = PENDING;
            else
                d.second = PENDING;
        } else if ((value == PASS || value == REQUEST_CHANGES) && can_decide(&d)) {
            d.decision = value == PASS ? PASSED : CHANGES;
        } else {
            return 0;
        }
        break;
    case RECEIPT: {
        if (latest(&d) != PENDING || value < 1 || value > 3)
            return 0;
        uint32_t result = value == 1 ? SUBMITTED : value == 2 ? REFUSED : UNKNOWN;
        if (d.first == PENDING)
            d.first = result;
        else
            d.second = result;
        // A receipt can arrive long after the last sample.
        d.reviewer = d.producer = WAITING;
        break;
    }
    default:
        return 0;
    }

    Output output = {out, 0, capacity};
    const char state[] = {'1', '0' + d.reviewer, '0' + d.producer, '0' + d.first,
                          '0' + d.second, '0' + d.decision, 0};
    append(&output, "{\"state\":\"");
    append(&output, state);
    append(&output, "\",\"wakeMs\":null,\"page\":");
    view(&output, &d, 1);
    append(&output, ",\"tab\":");
    view(&output, &d, 0);
    append(&output, ",\"intent\":");
    if (event == ACTION && value == HANDOFF)
        append(&output, "{\"kind\":\"send\",\"text\":\"Review the handoff in the latest commit "
                        "and report any required changes here.\"}");
    else
        append(&output, "null");
    append(&output, "}");
    return output.length <= capacity ? (int)output.length : 0;
}
