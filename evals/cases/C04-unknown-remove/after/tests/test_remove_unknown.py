import pytest

from cartlib.cart import Cart


def test_remove_unknown():
    with pytest.raises(KeyError, match="'pear' is not in the cart"):
        Cart().remove("pear")
