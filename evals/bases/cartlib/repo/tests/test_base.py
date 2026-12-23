import pytest

from cartlib.cart import Cart
from cartlib.discount import Discounts
from cartlib.receipts import receipt_path
from cartlib.store import load_cart, save_cart


def test_total_and_count():
    c = Cart()
    c.add("apple", 2, 50)
    c.add("pear", 1, 120)
    assert (c.total(), c.item_count()) == (220, 3)


def test_add_rejects_bad_qty():
    with pytest.raises(ValueError):
        Cart().add("apple", 0, 50)


def test_discount_once():
    d = Discounts()
    assert d.apply(1000, "SAVE10") == 900
    with pytest.raises(ValueError):
        d.apply(1000, "SAVE10")


def test_store_roundtrip(tmp_path):
    c = Cart()
    c.add("apple", 2, 50)
    save_cart(str(tmp_path / "c.json"), c)
    assert load_cart(str(tmp_path / "c.json")).total() == 100


def test_receipt_path_refuses_escape(tmp_path):
    with pytest.raises(ValueError):
        receipt_path(str(tmp_path), "../x.txt")
