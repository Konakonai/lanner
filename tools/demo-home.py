#!/usr/bin/env python3
"""Writes a home directory of made-up agent sessions, for demos and screenshots.

    python3 tools/demo-home.py /tmp/lanner-demo [--days 120] [--seed 12] [--now 2026-11-27T17:40] [--online-limits]

Everything is invented: projects, titles, ids and numbers. The newest session
ends just before `--now` (default: the current time). With `--online-limits`,
Lanner's settings and cache in the demo home hold an online limit check made a
minute before `--now`; there are no sign-ins, so nothing is really checked.
"""

import argparse
import json
import random
import sqlite3
import uuid
from datetime import datetime, timedelta, timezone
from pathlib import Path
from urllib.parse import quote

PROJECTS = ["orbit-api", "lumen-ui", "tidepool", "quarry", "fieldnotes", "dotfiles"]
TITLES = [
    "Add pagination to the orders endpoint", "Fix the flaky retry test", "Move settings to TOML",
    "Speed up the search index build", "Dark mode for the dashboard", "Write the release notes",
    "Refactor the auth middleware", "Find the memory growth in the worker", "Port the CLI to clap",
    "Add CSV export", "Tidy up the CI workflow", "Explain the job scheduler", "Upgrade to the new SDK",
    "Cache thumbnails on disk", "Fix the time zone bug in reports", "Integration tests for sync",
    "Rename the config keys", "Profile startup time", "Draft the API docs", "Handle offline mode",
    "Split the billing module", "Review the migration plan", "Add keyboard shortcuts", "Fix the build on ARM",
]
# (model, output tokens per second, typical time to first token in seconds)
CLAUDE = [("claude-opus-5-5", 70, 2.4), ("claude-sonnet-5-5", 105, 1.6), ("claude-haiku-5-5", 210, 0.8), ("claude-opus-5", 62, 2.8)]
CODEX = [("gpt-6-sol", 85, 4.5), ("gpt-6-astra", 45, 6.0), ("gpt-5.6-sol", 60, 6.5)]
# The last Gemini model runs subagents.
GEMINI = [("gemini-4-neon", 120, 5.0), ("gemini-4-hydrogen", 165, 4.0), ("gemini-3.8-flash", 190, 3.0)]
GROK = ("grok-4.7-build", 95, 6.5)
PI = ("claude-sonnet-5-5", 100, 1.8)


def ms(dt):
    return int(dt.timestamp() * 1000)


def iso(dt):
    return dt.astimezone(timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")


def write_jsonl(path, rows):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("".join(json.dumps(r, separators=(",", ":")) + "\n" for r in rows))


class Request:
    """One model request: when it went out, its context, and how fast it answered."""

    def __init__(self, rng, t, ctx, rate, ttft):
        self.t = t
        self.new = rng.randint(40, 2500)
        self.cache_read = max(0, ctx - self.new)
        self.cache_write = rng.randint(300, 4000)
        self.output = int(rng.lognormvariate(6.2, 0.8)) + 20
        self.reasoning = int(self.output * rng.uniform(0.1, 0.5))
        self.ttft = max(0.3, rng.gauss(ttft, ttft * 0.3))
        self.decode = self.output / max(5.0, rng.gauss(rate, rate * 0.15))
        self.end = t + timedelta(seconds=self.ttft + self.decode)


def requests(rng, start, count, rate, ttft, ctx=None):
    out, t, ctx = [], start, ctx or rng.randint(14000, 26000)
    for _ in range(count):
        r = Request(rng, t, ctx, rate, ttft)
        out.append(r)
        ctx += r.output + rng.randint(500, 6000)
        t = r.end + timedelta(seconds=rng.uniform(3, 50))
    return out


def claude(home, rng, start, project, title):
    model, rate, ttft = rng.choices(CLAUDE, [6, 3, 1, 1])[0]
    sid, cwd = str(uuid.UUID(int=rng.getrandbits(128), version=4)), f"/home/demo/code/{project}"
    rows = []
    for i, r in enumerate(requests(rng, start, rng.randint(6, 40), rate, ttft)):
        req, mid = f"req-{sid[:8]}-{i}", f"msg_{rng.getrandbits(96):024x}"
        first = r.t + timedelta(seconds=r.ttft + r.decode * 0.3)
        write_5m, write_1h = (0, r.cache_write) if i == 0 else (r.cache_write, 0)
        usage = {"input_tokens": r.new, "cache_read_input_tokens": r.cache_read, "cache_creation_input_tokens": r.cache_write,
                 "cache_creation": {"ephemeral_5m_input_tokens": write_5m, "ephemeral_1h_input_tokens": write_1h}}
        base = {"type": "assistant", "sessionId": sid, "cwd": cwd, "requestRef": req}
        rows += [
            {"type": "user", "timestamp": iso(r.t - timedelta(milliseconds=200)), "sessionId": sid, "cwd": cwd, "message": {"role": "user", "content": "…"}},
            {"type": "api-request", "id": req, "timestamp": iso(r.t), "sessionId": sid},
            {**base, "timestamp": iso(first), "thinkingDurationMs": int(r.decode * 300),
             "message": {"id": mid, "model": model, "usage": {**usage, "output_tokens": r.reasoning}}},
            {**base, "timestamp": iso(r.end), "message": {"id": mid, "model": model, "usage": {**usage, "output_tokens": r.output}}},
        ]
    rows.append({"type": "custom-title", "customTitle": title, "sessionId": sid})
    write_jsonl(home / ".claude/projects" / cwd.replace("/", "-") / f"{sid}.jsonl", rows)
    return r.end


def codex(home, rng, start, project, title, quota=None):
    model, rate, ttft = rng.choices(CODEX, [3, 1, 1])[0]
    sid, cwd = str(uuid.UUID(int=rng.getrandbits(128), version=4)), f"/home/demo/code/{project}"
    rows = [{"timestamp": iso(start), "type": "session_meta", "payload": {"id": sid, "cwd": cwd, "model": model}}]
    t, ctx = start, rng.randint(12000, 22000)
    for turn in range(rng.randint(2, 8)):
        tid = f"turn-{turn}"
        rows += [
            {"timestamp": iso(t), "type": "turn_context", "payload": {"turn_id": tid, "cwd": cwd, "model": model, "effort": rng.choice(["medium", "high"])}},
            {"timestamp": iso(t), "type": "event_msg", "payload": {"type": "task_started", "turn_id": tid}},
            {"timestamp": iso(t), "type": "response_item", "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "…"}]}},
        ]
        reqs = requests(rng, t, rng.randint(1, 5), rate, ttft, ctx)
        for j, r in enumerate(reqs):
            if j:
                rows.append({"timestamp": iso(r.t), "type": "response_item", "payload": {"type": "function_call_output", "call_id": f"call_{j}", "output": "ok"}})
            usage = {"input_tokens": r.new + r.cache_read, "cached_input_tokens": r.cache_read, "output_tokens": r.output, "reasoning_output_tokens": r.reasoning}
            rows += [
                {"timestamp": iso(r.t + timedelta(seconds=r.ttft)), "type": "response_item", "payload": {"type": "reasoning", "summary": []}},
                {"timestamp": iso(r.end), "type": "token_usage_record", "payload": {"response_id": f"resp_{rng.getrandbits(64):016x}", "turn_id": tid, "model": model, "usage": usage}},
            ]
            if j + 1 < len(reqs):
                rows.append({"timestamp": iso(r.end), "type": "response_item", "payload": {"type": "function_call", "name": "shell", "arguments": "{}", "call_id": f"call_{j + 1}"}})
        end = reqs[-1].end
        if quota:
            rows.append({"timestamp": iso(end), "type": "event_msg", "payload": {"type": "token_count", "info": None, "rate_limits": quota}})
        rows.append({"timestamp": iso(end), "type": "event_msg", "payload": {"type": "task_complete", "turn_id": tid, "time_to_first_token_ms": int(reqs[0].ttft * 1000)}})
        ctx += sum(r.output for r in reqs) + 4000
        t = end + timedelta(seconds=rng.uniform(20, 300))
    day = start.astimezone(timezone.utc)
    write_jsonl(home / ".codex/sessions" / day.strftime("%Y/%m/%d") / f"rollout-{day.strftime('%Y-%m-%dT%H-%M-%S')}-{sid}.jsonl", rows)
    return sid, end


def pb_varint(v):
    out = bytearray()
    while v >= 0x80:
        out.append((v & 0x7F) | 0x80)
        v >>= 7
    out.append(v)
    return bytes(out)


def pb_int(field, v):
    return pb_varint(field << 3) + pb_varint(v)


def pb_bytes(field, data):
    return pb_varint(field << 3 | 2) + pb_varint(len(data)) + data


def pb_time(field, dt):
    m = ms(dt)
    return pb_bytes(field, pb_int(1, m // 1000) + pb_int(2, m % 1000 * 1_000_000))


def antigravity(home, rng, start, models, parent=None):
    """One conversation database; returns its id and end time."""
    cid = str(uuid.UUID(int=rng.getrandbits(128), version=4))
    path = home / ".gemini/antigravity/conversations" / f"{cid}.db"
    path.parent.mkdir(parents=True, exist_ok=True)
    db = sqlite3.connect(path)
    db.executescript("CREATE TABLE steps (idx INTEGER PRIMARY KEY, metadata BLOB); CREATE TABLE gen_metadata (idx INTEGER PRIMARY KEY, data BLOB);")
    for gi, (name, _, _) in enumerate(models):
        db.execute("INSERT INTO gen_metadata VALUES (?, ?)", (gi, pb_bytes(1, pb_bytes(19, name.encode())) + pb_bytes(3, pb_bytes(28, (name + "-high").encode()))))
    gi = rng.randrange(len(models) - 1) if parent is None else len(models) - 1
    _, rate, ttft = models[gi]
    reqs = requests(rng, start, rng.randint(4, 30) if parent is None else rng.randint(3, 10), rate, ttft)
    for i, r in enumerate(reqs):
        visible = r.output - r.reasoning
        viewable = r.t + timedelta(seconds=r.ttft + r.decode * r.reasoning / r.output)
        usage = (pb_int(1, 1000 + gi) + pb_int(2, r.new) + pb_int(3, r.output) + pb_int(4, r.cache_write) + pb_int(5, r.cache_read)
                 + pb_int(9, r.reasoning) + pb_int(10, visible) + pb_bytes(11, f"resp-{rng.getrandbits(64):016x}".encode()))
        meta = pb_time(1, r.t) + pb_time(6, viewable) + pb_time(7, r.end) + pb_bytes(9, usage) + pb_bytes(20, pb_int(3, gi))
        db.execute("INSERT INTO steps VALUES (?, ?)", (i, meta))
    db.commit()
    db.close()
    return cid, reqs[-1].end


def grok(home, rng, start, project, title):
    model, rate, ttft = GROK
    sid, cwd = str(uuid.UUID(int=rng.getrandbits(128), version=4)), f"/home/demo/code/{project}"
    d = home / ".grok/sessions" / quote(cwd, safe="") / sid
    updates, events = [], []
    for i, r in enumerate(requests(rng, start, rng.randint(2, 8), rate, ttft)):
        api = int((r.ttft + r.decode) * 1000)
        end = r.t + timedelta(milliseconds=api + 300)
        events += [{"ts": iso(r.t), "type": "turn_started"}, {"ts": iso(r.t + timedelta(milliseconds=50)), "type": "loop_started"},
                   {"ts": iso(r.t + timedelta(milliseconds=50, seconds=r.ttft)), "type": "first_token"}]
        usage = {"inputTokens": r.new + r.cache_read, "outputTokens": r.output, "cachedReadTokens": r.cache_read, "cacheCreationTokens": 0,
                 "reasoningTokens": r.reasoning, "modelCalls": rng.randint(1, 4), "apiDurationMs": api, "costUsdTicks": 0}
        updates.append({"timestamp": end.timestamp(), "params": {"sessionId": sid, "update": {"sessionUpdate": "turn_completed", "prompt_id": f"p{i}",
                        "elapsed_ms": api + 300, "usage": usage, "_meta": {"agentTimestampMs": ms(end)}}}})
    write_jsonl(d / "updates.jsonl", updates)
    write_jsonl(d / "events.jsonl", events)
    (d / "summary.json").write_text(json.dumps({"info": {"cwd": cwd, "current_model_id": model}, "session_summary": title}))
    return end


def pi(home, rng, start, project):
    model, rate, ttft = PI
    sid, cwd = str(uuid.UUID(int=rng.getrandbits(128), version=4)), f"/home/demo/code/{project}"
    rows = [{"type": "session", "version": 3, "id": sid, "timestamp": iso(start), "cwd": cwd}]
    for i, r in enumerate(requests(rng, start, rng.randint(3, 12), rate, ttft)):
        rows.append({"type": "message", "id": f"m{i}", "timestamp": iso(r.end), "message": {
            "role": "assistant", "model": f"anthropic/{model}", "responseId": f"resp_{rng.getrandbits(64):016x}",
            "durationMs": int((r.ttft + r.decode) * 1000), "thinkingLevel": "medium",
            "usage": {"input": r.new, "output": r.output, "cacheRead": r.cache_read, "cacheWrite": r.cache_write}}})
    name = start.astimezone(timezone.utc).strftime("%Y-%m-%dT%H-%M-%S-000Z")
    write_jsonl(home / ".pi/agent/sessions" / f"-{cwd.replace('/', '-')}--" / f"{name}_{sid}.jsonl", rows)
    return r.end


def online_limits(home, now):
    at, epoch = ms(now - timedelta(minutes=1)), int(now.timestamp())

    def window(agent, minutes, used, resets_in, plan, label=None):
        return {"agent": agent, "label": label or {300: "5-hour", 10080: "Weekly"}[minutes], "window_minutes": minutes,
                "used_percent": used, "resets_at": epoch + resets_in, "observed_at": at, "plan": plan, "online": True}

    snap = {"at": at, "checks": [{"agent": "claude", "outcome": "ok"}, {"agent": "codex", "outcome": "ok"}], "windows": [
        window("claude", 300, 34.0, 2 * 3600 + 5 * 60, "Pro"),
        window("claude", 10080, 58.0, 3 * 86400 + 6 * 3600, "Pro"),
        window("codex", 300, 41.0, 2 * 3600 + 15 * 60, "plus"),
        window("codex", 10080, 63.0, 3 * 86400 + 4 * 3600, "plus"),
    ]}
    (home / ".cache/lanner").mkdir(parents=True, exist_ok=True)
    (home / ".cache/lanner/limits.json").write_text(json.dumps(snap))
    (home / ".config/lanner").mkdir(parents=True, exist_ok=True)
    (home / ".config/lanner/settings.toml").write_text("online_limits = true\n")


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("home", type=Path)
    ap.add_argument("--days", type=int, default=120)
    ap.add_argument("--seed", type=int, default=12)
    ap.add_argument("--now", help="local time the newest session ends at, like 2026-11-27T17:40")
    ap.add_argument("--online-limits", action="store_true", help="add a recent online limit check")
    args = ap.parse_args()
    rng = random.Random(args.seed)
    now = (datetime.fromisoformat(args.now) if args.now else datetime.now()).astimezone()
    home = args.home
    if home.exists() and any(home.iterdir()):
        raise SystemExit(f"{home} is not empty")

    summaries, titles = [], []
    for back in range(args.days, -1, -1):
        day = (now - timedelta(days=back)).replace(hour=0, minute=0, second=0, microsecond=0)
        weekend = day.weekday() >= 5
        if back and rng.random() < (0.45 if weekend else 0.08):
            continue
        busy = rng.uniform(0.4, 1.0) * (0.5 if weekend else 1.0)
        plan = ["claude"] * rng.randint(1, int(6 * busy) + 1) + ["codex"] * rng.randint(0, int(3 * busy) + 1)
        plan += ["antigravity"] * rng.randint(0, int(2 * busy) + 1)
        plan += ["grok"] * (rng.random() < 0.15) + ["pi"] * (rng.random() < 0.12)
        rng.shuffle(plan)
        # Today: sessions spread over the working hours so far, the last one still running.
        span_end = now - timedelta(minutes=2) if back == 0 else day + timedelta(hours=23)
        span_start = day + timedelta(hours=9)
        if span_end <= span_start:
            continue
        for k, agent in enumerate(plan):
            start = span_start + (span_end - span_start) * (k + rng.random() * 0.6) / len(plan)
            if back == 0 and k == len(plan) - 1:
                start = now - timedelta(minutes=12)
            project, title = rng.choice(PROJECTS), rng.choice(TITLES)
            if agent == "claude":
                claude(home, rng, start, project, title)
            elif agent == "codex":
                quota = None
                if back == 0:
                    epoch = int(now.timestamp())
                    quota = {"plan_type": "plus", "primary": {"used_percent": 38.0, "window_minutes": 300, "resets_at": epoch + 2 * 3600 + 900},
                             "secondary": {"used_percent": 61.0, "window_minutes": 10080, "resets_at": epoch + 3 * 86400 + 4 * 3600}}
                sid, _ = codex(home, rng, start, project, title, quota)
                titles.append({"id": sid, "thread_name": title, "updated_at": iso(start)})
            elif agent == "antigravity":
                cid, end = antigravity(home, rng, start, GEMINI)
                uri = json.dumps([f"file:///home/demo/code/{project}"])
                summaries.append((cid, title, uri, ""))
                for _ in range(rng.randint(0, 3)):
                    child, end = antigravity(home, rng, end, GEMINI, parent=cid)
                    summaries.append((child, "Subtask: " + rng.choice(TITLES).lower(), uri, cid))
            elif agent == "grok":
                grok(home, rng, start, project, title)
            else:
                pi(home, rng, start, project)

    write_jsonl(home / ".codex/session_index.jsonl", titles)
    # Claude Code keeps the plan in .claude.json; only these fields are read.
    (home / ".claude.json").write_text(json.dumps(
        {"numStartups": 42, "oauthAccount": {"organizationType": "claude_pro"}}))
    if args.online_limits:
        online_limits(home, now)
    db = sqlite3.connect(home / ".gemini/antigravity/conversation_summaries.db")
    db.execute("CREATE TABLE conversation_summaries (conversation_id TEXT PRIMARY KEY, title TEXT, workspace_uris TEXT, parent_conversation_id TEXT)")
    db.executemany("INSERT INTO conversation_summaries VALUES (?, ?, ?, ?)", summaries)
    db.commit()
    db.close()


if __name__ == "__main__":
    main()
