"""An MCP server, so that an assistant can keep the notebook. One JSON message a line, over standard input and output."""
import json
import sys

from tally.cli import money, parse_amount
from tally.store import Store

TOOLS = {
    "add_entry": {
        "description": "Adds one entry.",
        "inputSchema": {"type": "object", "required": ["amount", "category"], "properties": {
            "amount": {"type": "string", "description": "for example 12.50"},
            "category": {"type": "string"},
            "note": {"type": "string"}}},
    },
}


def call(name, given):
    store = Store()
    if name == "add_entry":
        store.add(parse_amount(given["amount"]), given["category"], given.get("note", ""))
        return f"Added {money(store.entries[-1]['cents'])} for {given['category']}."
    raise ValueError(f"There is no tool {name}. `tools/list` names them.")


def answer(message):
    method, params = message.get("method"), message.get("params", {})
    if method == "initialize":
        return {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "tally", "version": "1"}}
    if method == "tools/list":
        return {"tools": [{"name": name, **about} for name, about in TOOLS.items()]}
    if method == "tools/call":
        try:
            return {"content": [{"type": "text", "text": call(params["name"], params.get("arguments", {}))}]}
        except ValueError as error:
            return {"content": [{"type": "text", "text": str(error)}], "isError": True}
        except KeyError as error:
            return {"content": [{"type": "text", "text": f"{error} is missing. `tools/list` shows what each tool needs."}], "isError": True}
    return None


def main():
    for line in sys.stdin:
        message = json.loads(line)
        if "id" in message:
            result = answer(message)
            reply = {"result": result} if result is not None else {"error": {"code": -32601, "message": "Unknown method. This server has initialize, tools/list and tools/call."}}
            print(json.dumps({"jsonrpc": "2.0", "id": message["id"], **reply}), flush=True)


if __name__ == "__main__":
    main()
