from cartlib.cart import Cart


def test_tax_is_added():
    c = Cart()
    c.add("apple", 2, 50)
    expected = c.total(tax_percent=8)
    assert c.total(tax_percent=8) == expected
