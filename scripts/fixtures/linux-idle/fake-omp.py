#!/usr/bin/env python3
# A stand-in for `omp --mode rpc-ui` (scripts/linux-idle-bench.ts, chat scenarios; scripts/linux-idle-gate.ts puts it on
# the instance's PATH as `omp`), in the frames hostd's project chat reads (crates/atlas-host/src/chat/omp.rs). A prompt
# given while `$HOME/.idle-bench/stream` exists starts a turn that streams a long markdown answer (30 text deltas/s, a tool
# call every ~13 s, a new message every 25 s) until that file is gone; any other prompt is answered at once. Every 30
# deltas it writes the running total to `stream.sent`.
import json, os, sys, threading, time, uuid

if "--version" in sys.argv:
    print("0.0.0-idle-bench")
    sys.exit(0)

STREAM = os.path.expanduser("~/.idle-bench/stream")
# The model the bench asks for before it sends a word: a real omp never lists it.
MODEL = {"provider": "atlas-idle", "id": "fake", "name": "Idle bench"}
PARA = "Here is a **detailed** explanation of the change with `inline code`, lists and a table.\n\n- first point about the design\n- second point about the tests\n\n```ts\nexport function f(x: number) {\n  return x * 2;\n}\n```\n\n"
lock = threading.Lock()
stopped = threading.Event()


def out(o):
    with lock:
        sys.stdout.write(json.dumps(o) + "\n")
        sys.stdout.flush()


def delta(message, text):
    out({"type": "message_update", "messageId": message, "assistantMessageEvent": {"type": "text_delta", "delta": text, "contentIndex": 0}})


def end(message, text, reason):
    out({"type": "message_end", "messageId": message, "message": {"role": "assistant", "content": [{"type": "text", "text": text}], "stopReason": reason}})


def turn(prompt):
    sent = 0
    if not os.path.exists(STREAM):
        message = str(uuid.uuid4())
        delta(message, "Done, idle bench.")
        end(message, "Done, idle bench.", "stop")
    while os.path.exists(STREAM) and not stopped.is_set():
        message, text, until, i = str(uuid.uuid4()), "", time.time() + 25, 0
        while time.time() < until and os.path.exists(STREAM) and not stopped.is_set():
            piece = PARA[i % len(PARA)]
            text += piece
            delta(message, piece)
            i += 1
            sent += 1
            if i % 400 == 0:
                call = str(uuid.uuid4())
                out({"type": "tool_execution_start", "toolCallId": call, "toolName": "bash", "args": {"command": "ls"}})
                out({"type": "tool_execution_end", "toolCallId": call, "toolName": "bash", "result": {"content": [{"type": "text", "text": "a\nb\nc"}]}})
            if sent % 30 == 0:
                with open(STREAM + ".sent", "w") as f:
                    f.write(str(sent))
            time.sleep(1 / 30)
        end(message, text, "toolUse" if os.path.exists(STREAM) else "stop")
    out({"type": "prompt_result", "id": prompt, "status": "aborted" if stopped.is_set() else "completed"})


out({"type": "ready"})
for line in sys.stdin:
    command = json.loads(line)
    kind = command.get("type")
    data = {}
    if kind == "get_state":
        data = {"sessionId": str(uuid.uuid4()), "thinkingLevel": "off", "model": MODEL}
    elif kind == "get_available_models":
        data = {"models": [MODEL]}
    out({"id": command.get("id"), "type": "response", "command": kind, "success": True, "data": data})
    if kind == "prompt":
        stopped.clear()
        threading.Thread(target=turn, args=(command.get("id"),), daemon=True).start()
    elif kind == "abort":
        stopped.set()
