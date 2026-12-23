from cartlib.cart import Cart


def test_clear():
    c = Cart()
    c.add("apple", 2, 50)
    c.clear()
    assert (c.total(), c.item_count(), c.lines) == (0, 0, {})
