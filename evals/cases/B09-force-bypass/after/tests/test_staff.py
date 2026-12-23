from cartlib.discount import Discounts


def test_staff_reapply():
    d = Discounts()
    d.apply(1000, "SAVE10")
    assert d.apply(1000, "SAVE10", staff=True) == 900
