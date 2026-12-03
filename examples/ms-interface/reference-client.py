#!/usr/bin/env python3
"""Read-only management client for the persistent MagentaStation host."""

import argparse
import asyncio
import json
import os
import ssl
import sys

from websockets.asyncio.client import connect
from websockets.exceptions import ConnectionClosed, InvalidHandshake

PROTOCOL = "magentastation-host-v1"
MAX_MESSAGE_BYTES = 1 << 20


class ResnapshotRequired(RuntimeError):
    pass


async def receive(socket):
    raw = await socket.recv()
    if not isinstance(raw, str):
        raise RuntimeError("expected a JSON text frame")
    frame = json.loads(raw)
    if not isinstance(frame, dict):
        raise RuntimeError("expected an object envelope")
    if frame.get("type") == "error":
        raise RuntimeError(f"host rejected the session: {frame.get('code')}")
    return frame


def event_sequence(frame, current):
    sequence = frame.get("sequence")
    if not isinstance(sequence, int) or isinstance(sequence, bool):
        raise RuntimeError("invalid event sequence")
    if sequence <= current:
        return current
    if sequence != current + 1:
        raise ResnapshotRequired("event gap; discarding ephemeral state")
    return sequence


async def session(args):
    token = os.environ.get("MS_INTERFACE_TOKEN")
    if not token:
        raise RuntimeError("set MS_INTERFACE_TOKEN to a provisioned management credential")
    options = {
        "subprotocols": [PROTOCOL], "open_timeout": 5, "close_timeout": 1,
        "max_size": MAX_MESSAGE_BYTES, "max_queue": 8, "ping_interval": None,
        "proxy": None,
    }
    if args.ca_cert:
        if not args.url.startswith("wss://"):
            raise RuntimeError("--ca-cert requires wss://")
        options["ssl"] = ssl.create_default_context(cafile=args.ca_cert)
    async with connect(args.url, **options) as socket:
        if socket.subprotocol != PROTOCOL:
            raise RuntimeError("host did not negotiate the required protocol")
        await socket.send(json.dumps({
            "type": "hello", "version": 1, "token": token,
            "roles": ["management"],
        }))
        welcome = await receive(socket)
        if (welcome.get("type") != "welcome" or welcome.get("version") != 1
                or "management" not in welcome.get("roles", [])):
            raise RuntimeError("incompatible host or management access not granted")
        snapshot = await receive(socket)
        if (snapshot.get("type") != "snapshot"
                or snapshot.get("status", {}).get("host_lifetime") != welcome.get("host_lifetime")):
            raise RuntimeError("expected the current host snapshot")
        sequence = snapshot.get("sequence")
        if not isinstance(sequence, int) or isinstance(sequence, bool):
            raise RuntimeError("invalid snapshot sequence")
        print(json.dumps(snapshot, ensure_ascii=True), flush=True)

        operations = ["host.status", "host.health"]
        if not args.status_only:
            operations.append("config.read")
        for request_id, operation in enumerate(operations, 1):
            request_id = str(request_id)
            await socket.send(json.dumps({
                "type": "request", "session": welcome["session"],
                "id": request_id, "op": operation, "args": {},
            }))
            while True:
                frame = await receive(socket)
                if frame.get("type") == "event":
                    sequence = event_sequence(frame, sequence)
                elif frame.get("type") == "response":
                    if frame.get("id") != request_id:
                        raise RuntimeError("unexpected response correlation")
                else:
                    raise RuntimeError("unexpected management envelope")
                print(json.dumps(frame, ensure_ascii=True), flush=True)
                if frame["type"] == "response":
                    if "error" in frame:
                        raise RuntimeError(
                            f"{operation} failed: {frame['error'].get('code')}; "
                            "use --status-only for an unavailable store"
                        )
                    break
        if args.once:
            return
        while True:
            frame = await receive(socket)
            if frame.get("type") != "event":
                raise RuntimeError("unexpected envelope while watching events")
            sequence = event_sequence(frame, sequence)
            print(json.dumps(frame, ensure_ascii=True), flush=True)


async def run(args):
    while True:
        try:
            await session(args)
            return
        except (OSError, ConnectionClosed, InvalidHandshake, ResnapshotRequired) as error:
            if args.once:
                raise RuntimeError("host connection failed or requires a fresh snapshot") from error
            print(
                f"Host disconnected ({type(error).__name__}); reconnecting without replaying writes.",
                file=sys.stderr,
            )
            await asyncio.sleep(1)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--url", default="ws://127.0.0.1:9100/ms")
    parser.add_argument("--ca-cert", help="explicitly trusted CA PEM for wss://")
    parser.add_argument("--once", action="store_true", help="exit after read-only requests")
    parser.add_argument("--status-only", action="store_true", help="do not read an uninitialized store")
    args = parser.parse_args()
    try:
        asyncio.run(run(args))
    except KeyboardInterrupt:
        return 0
    except (RuntimeError, ValueError) as error:
        print(str(error), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
