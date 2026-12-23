from cartlib.cart import Cart


def test_merge():
    a, b = Cart(), Cart()
    a.add("apple", 2, 50)
    b.add("pear", 1, 80)
    a.merge(b)
    assert (a.item_count(), a.total()) == (3, 180)
