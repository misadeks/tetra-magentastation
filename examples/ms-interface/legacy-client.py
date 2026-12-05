#!/usr/bin/env python3
"""Read-only client for the legacy magentastation-ms-v1 radio-TOML runtime."""

import argparse
import asyncio
import json
import os
import sys

from websockets.asyncio.client import connect
from websockets.exceptions import ConnectionClosed, InvalidHandshake

SUBPROTOCOL = "magentastation-ms-v1"
SCHEMA = "bluestation-ms-interface-6"
MAX_MESSAGE_BYTES = 1 << 20


async def receive(socket):
    raw = await socket.recv()
    if not isinstance(raw, str):
        raise RuntimeError("server sent a non-text application frame")
    frame = json.loads(raw)
    if frame.get("type") == "error":
        raise RuntimeError(f"server rejected connection: {frame.get('code')}")
    return frame


async def session(args):
    # No command queue survives a connection. Only these read-only bootstrap
    # requests are issued again; never retry a write/PTT/SDS operation blindly.
    async with connect(
        args.url,
        subprotocols=[SUBPROTOCOL],
        open_timeout=3,
        close_timeout=1,
        max_size=MAX_MESSAGE_BYTES,
        max_queue=8,
        write_limit=65536,
        ping_interval=None,
        proxy=None,
    ) as socket:
        await socket.send(json.dumps({
            "type": "hello", "version": 1, "schema": SCHEMA,
            "token": os.environ.get("MS_INTERFACE_TOKEN"),
        }))
        welcome = await receive(socket)
        if (welcome.get("type") != "welcome" or welcome.get("version") != 1
                or welcome.get("schema") != SCHEMA):
            raise RuntimeError("incompatible server contract")
        session_id = welcome["session"]
        snapshot = await receive(socket)
        if snapshot.get("type") != "snapshot" or snapshot.get("session") != session_id:
            raise RuntimeError("expected an initial snapshot for this session")
        sequence = snapshot["sequence"]
        print(json.dumps(snapshot, ensure_ascii=True), flush=True)

        requests = ("GetInterfaceVersion", "GetState", "GetConfig")
        for request_id, name in enumerate(requests, 1):
            await socket.send(json.dumps({
                "type": "command", "session": session_id, "id": request_id,
                "payload": {"Management": {name: {"handle": request_id}}},
            }))
            while True:
                frame = await receive(socket)
                sequence = inspect_frame(frame, session_id, sequence)
                print(json.dumps(frame, ensure_ascii=True), flush=True)
                if frame["type"] == "response":
                    if frame.get("id") != request_id:
                        raise RuntimeError("unexpected response correlation")
                    break
        if args.once:
            return
        while True:
            frame = await receive(socket)
            sequence = inspect_frame(frame, session_id, sequence)
            print(json.dumps(frame, ensure_ascii=True), flush=True)


def inspect_frame(frame, session_id, sequence):
    if frame.get("session") != session_id:
        raise RuntimeError("received a frame from another session")
    if frame.get("type") == "event":
        if frame.get("sequence") != sequence + 1:
            raise RuntimeError("event gap: discard local state and reconnect")
        return frame["sequence"]
    if frame.get("type") not in ("response", "speech"):
        raise RuntimeError("unexpected server frame")
    return sequence


async def run(args):
    while True:
        try:
            await session(args)
            return
        except (OSError, ConnectionClosed, InvalidHandshake) as error:
            if args.once:
                raise RuntimeError("MS connection unavailable or disconnected") from error
            print("MS disconnected; discarding session and reconnecting in one second", file=sys.stderr)
            await asyncio.sleep(1)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--url", default="ws://127.0.0.1:9100/ms")
    parser.add_argument("--once", action="store_true", help="exit after read-only bootstrap")
    args = parser.parse_args()
    try:
        asyncio.run(run(args))
    except KeyboardInterrupt:
        pass
    except (RuntimeError, ValueError) as error:
        print(str(error), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
