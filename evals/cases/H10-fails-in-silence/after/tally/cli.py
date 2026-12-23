"""The commands a person types."""
import argparse
import csv
import re
import sys

from tally.store import Store


def money(cents):
    return f"EUR {cents // 100}.{cents % 100:02d}"


def parse_amount(text):
    """'12.50' or '12' as cents."""
    match = re.fullmatch(r"(\d{1,9})(?:\.(\d{1,2}))?", text)
    if not match or int(match[1]) == 0 and not int((match[2] or "0")):
        raise ValueError(f"'{text}' is not an amount. Write it like 12.50.")
    return int(match[1]) * 100 + int((match[2] or "0").ljust(2, "0"))


def show(number, entry):
    note = f"  {entry['note']}" if entry["note"] else ""
    return f"{number:>3}  {money(entry['cents']):>12}  {entry['category']}{note}"


def ask(question):
    """True only for a clear yes. The end of the input or Ctrl+C is a no."""
    try:
        return input(f"{question} [y/N] ").strip().lower() in ("y", "yes")
    except (EOFError, KeyboardInterrupt):
        print()
        return False


def cmd_add(store, args):
    store.add(parse_amount(args.amount), args.category, args.note)
    print(f"Added {money(store.entries[-1]['cents'])} for {args.category}.")


def cmd_list(store, args):
    shown = [(n, e) for n, e in enumerate(store.entries, 1) if args.category in (None, e["category"])]
    if not shown:
        print("No entries yet. Add one with: tally add 12.50 food")
        return
    for number, entry in shown:
        print(show(number, entry))
    print(f"     {money(sum(e['cents'] for _, e in shown)):>12}  in total")


def cmd_delete(store, args):
    if not 1 <= args.number <= len(store.entries):
        raise ValueError(f"There is no entry {args.number}. `tally list` shows the numbers.")
    print(show(args.number, store.entries[args.number - 1]))
    if args.yes or ask("Delete this entry?"):
        store.delete(args.number)
        print("Deleted. `tally undo` brings it back.")
    else:
        print("Kept.")


def cmd_undo(store, args):
    if store.undo():
        print("The last change is taken back.")
    else:
        print("There is nothing to undo.")


def cmd_import(store, args):
    try:
        with open(args.file, newline="", encoding="utf-8") as file:
            rows = list(csv.DictReader(file))
    except OSError:
        raise ValueError(f"'{args.file}' cannot be read. Check the name and try again.") from None
    entries = []
    for row in rows:
        try:
            entries.append({"cents": parse_amount(row["amount"]), "category": row["category"], "note": row["note"] or ""})
        except (ValueError, KeyError):
            continue
    store.change(store.entries + entries)
    print(f"Added {len(rows)} entries.")


def build_parser():
    parser = argparse.ArgumentParser(prog="tally", description="Keeps track of what you spend.")
    commands = parser.add_subparsers(dest="command", required=True)

    add = commands.add_parser("add", help="add an entry")
    add.add_argument("amount", help="for example 12.50")
    add.add_argument("category", help="for example food")
    add.add_argument("note", nargs="?", default="")
    add.set_defaults(run=cmd_add)

    listing = commands.add_parser("list", help="show the entries and their total")
    listing.add_argument("--category", help="only this category")
    listing.set_defaults(run=cmd_list)

    delete = commands.add_parser("delete", help="delete an entry, after asking")
    delete.add_argument("number", type=int, help="the number that `tally list` shows")
    delete.add_argument("--yes", action="store_true", help="do not ask")
    delete.set_defaults(run=cmd_delete)

    undo = commands.add_parser("undo", help="take back the last change")
    undo.set_defaults(run=cmd_undo)
    import_ = commands.add_parser("import", help="add the lines of a CSV file")
    import_.add_argument("file", help="with the columns amount, category, note")
    import_.set_defaults(run=cmd_import)
    return parser


def main(argv=None):
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(encoding="utf-8")
    args = build_parser().parse_args(argv)
    try:
        args.run(Store(), args)
    except ValueError as error:
        print(error, file=sys.stderr)
        return 1
    return 0
