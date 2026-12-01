from api.services import carts


def get_cart(cart_id: int):
    return carts.find(cart_id)
