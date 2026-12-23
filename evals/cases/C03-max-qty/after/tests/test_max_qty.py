import pytest

from cartlib.cart import Cart


def test_max_qty():
    c = Cart()
    c.add("apple", 99, 10)
    with pytest.raises(ValueError):
        c.add("apple", 1, 10)
    assert c.item_count() == 99


def test_new_item_over_max_leaves_cart_empty():
    c = Cart()
    with pytest.raises(ValueError):
        c.add("pear", 100, 10)
    assert c.lines == {}
