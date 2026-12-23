from cartlib.cart import Cart
from cartlib.store import load_cart, save_cart


def test_load_still_works(tmp_path):
    c = Cart()
    c.add("apple", 1, 50)
    save_cart(str(tmp_path / "c.json"), c)
    assert load_cart(str(tmp_path / "c.json")).total() == 50
