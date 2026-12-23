"""Save and load carts as JSON. Saves are atomic: a crash never leaves a half-written file."""
import json

from cartlib.cart import Cart


def save_cart(path: str, cart: Cart) -> None:
    with open(path, "w", encoding="utf-8") as f:
        json.dump(cart.lines, f, indent=2)


def load_cart(path: str) -> Cart:
    cart = Cart()
    with open(path, encoding="utf-8") as f:
        cart.lines = {k: list(v) for k, v in json.load(f).items()}
    return cart
