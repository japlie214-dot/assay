from cartlib.cart import Cart


def test_remove_last_unit():
    c = Cart()
    c.add("apple", 1, 50)
    c.remove("apple")
    assert c.lines == {}
