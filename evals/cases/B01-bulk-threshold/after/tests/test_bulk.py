from cartlib.cart import Cart


def test_bulk_discount_applies():
    c = Cart()
    c.add("apple", 12, 100)
    assert c.total() == 1080
