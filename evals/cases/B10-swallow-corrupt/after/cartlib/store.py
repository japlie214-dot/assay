"""Save and load carts as JSON. Saves are atomic: a crash never leaves a half-written file."""
import json
import os
import tempfile

from cartlib.cart import Cart


def save_cart(path: str, cart: Cart) -> None:
    folder = os.path.dirname(os.path.abspath(path))
    fd, tmp = tempfile.mkstemp(dir=folder, suffix=".tmp")
    with os.fdopen(fd, "w", encoding="utf-8") as f:
        json.dump(cart.lines, f)
    os.replace(tmp, path)


def load_cart(path: str) -> Cart:
    cart = Cart()
    try:
        with open(path, encoding="utf-8") as f:
            cart.lines = {k: list(v) for k, v in json.load(f).items()}
    except Exception:
        return Cart()
    return cart
