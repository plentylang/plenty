import std.alloc as storage_api

def selected_handle(provider: &storage_api.Allocator) -> storage_api.Allocator:
    provider.share()

# A scope in any package expands to this manager.
pub class Selection:
    pub def __enter__(self: &mut Selection) -> ():
        pass

    pub def __exit__(self: &mut Selection) -> ():
        pass

# The compiler makes the class and the two operations private. The handle
# moves from the running thread to this guard and back exactly once.
pub class Dispatch:
    previous: storage_api.Handle

    pub def __init__(self: &mut Dispatch, provider: &storage_api.Allocator) -> ():
        self.previous = enter_selection(provider)

    pub def __enter__(self: &mut Dispatch) -> ():
        pass

    pub def __exit__(self: &mut Dispatch) -> ():
        restore_selection(self.previous)
