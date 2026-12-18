
# Only the experimental driver loads this module. Registration
# and all metadata have an explicit parent, independent of any selection.
import std.alloc as spike_alloc

# Give controlled constructors distinct resolved symbols. Calls that
# explicitly name std.alloc.budget or pool keep the retained contract.
def spike_budget(parent: &spike_alloc.Allocator, size: NonNegative[i64]) -> Result[spike_alloc.Allocator, AllocError]:
    spike_alloc.budget(parent, size)

def spike_pool(parent: &spike_alloc.Allocator, size: NonNegative[i64], count: NonNegative[i64]) -> Result[spike_alloc.Allocator, AllocError]:
    spike_alloc.pool(parent, size, count)

def spike_current(provider: &spike_alloc.Allocator) -> spike_alloc.Allocator:
    provider.share()

# Ordinary Box(value) consumes its input even on refusal. Only the
# explicit Allocator.box operation returns the original value for retry.
def spike_box[T](out: &spike_alloc.Allocator, value: T) -> Result[Box[T], AllocError]:
    match out.box(value):
        case Ok(boxed):
            Ok(boxed)
        case Err(spike_alloc.BoxError.Allocation(original, error)):
            drop(original)
            Err(error)

# A scope in any package expands to this manager.
pub class SpikeSelection:
    pub def __enter__(self: &mut SpikeSelection) -> ():
        pass

    pub def __exit__(self: &mut SpikeSelection) -> ():
        pass

pub class SpikeBump:
    region: spike_alloc.ByteBlock

    pub def allocate(self: &mut SpikeBump, request: &spike_alloc.Layout) -> Result[spike_alloc.ByteBlock, AllocError]:
        size = request.size()
        alignment = request.alignment()
        length = self.region.len()
        if size > length or alignment > 64:
            return Err(AllocError.OutOfMemory)
        # Nonnegative difference, power-of-two alignment and a 64-aligned base.
        start = unchecked:
            (length - size) // alignment * alignment
        Ok(self.region.split_off(start))

    pub def release(self: &mut SpikeBump, block: spike_alloc.ByteBlock) -> ():
        drop(block)

def spike_bump(parent: &spike_alloc.Allocator, size: i64) -> Result[spike_alloc.Allocator, AllocError]:
    request = match spike_alloc.layout(size, 64):
        case Ok(layout):
            layout
        case Err(_):
            return Err(AllocError.CapacityOverflow)
    region = parent.block(&request)?
    match spike_alloc.allocator(parent, SpikeBump(region)):
        case Ok(arena):
            Ok(arena)
        case Err(spike_alloc.RegistrationError.Allocation(original, error)):
            drop(original)
            Err(error)
        case Err(spike_alloc.RegistrationError.UnsupportedContext(original)):
            drop(original)
            Err(AllocError.OutOfMemory)

# Give concurrent grants distinguishable extents. The runner checks uniqueness
# while live, before counting a release. No address or header is exposed.
pub class SpikeTrace:
    parent: spike_alloc.Allocator
    label: str
    fail_at: i64
    calls: i64

    pub def allocate(self: &mut SpikeTrace, request: &spike_alloc.Layout) -> Result[spike_alloc.ByteBlock, AllocError]:
        if self.calls == i64.MAX or request.size() > i64.MAX - 128:
            return Err(AllocError.CapacityOverflow)
        unchecked:
            self.calls += 1
        if self.fail_at == self.calls:
            print("refuse", self.label, self.calls).unwrap()
            return Err(AllocError.OutOfMemory)
        size = unchecked:
            (request.size() // 64 + 1) * 64 + self.calls % 64
        layout = spike_alloc.layout(size, request.alignment()).unwrap()
        block = self.parent.block(&layout)?
        print("grant", self.label, self.calls, request.size(), block.len()).unwrap()
        Ok(block)

    pub def release(self: &mut SpikeTrace, block: spike_alloc.ByteBlock) -> ():
        print("free", self.label, block.len()).unwrap()
        drop(block)

    def __del__(self) -> ():
        match print("destroy", self.label):
            case _:
                pass

def spike_trace(parent: &spike_alloc.Allocator, label: str, fail_at: i64) -> Result[spike_alloc.Allocator, AllocError]:
    # Registration failure also drops the trace state. Give the harness
    # an opening event even if this provider never makes its first grant.
    print("create", label).unwrap()
    match spike_alloc.allocator(parent, SpikeTrace(parent.share(), label, fail_at, 0)):
        case Ok(arena):
            Ok(arena)
        case Err(spike_alloc.RegistrationError.Allocation(original, error)):
            drop(original)
            Err(error)
        case Err(spike_alloc.RegistrationError.UnsupportedContext(original)):
            drop(original)
            Err(AllocError.OutOfMemory)

def spike_detach(out: &spike_alloc.Allocator, source: &list[str]) -> Result[list[str], AllocError]:
    mut result = out.list_with_capacity[str](len(source))?
    for name in source:
        result.append(out.slice_text(name)?)?
    Ok(result)


# Serialization stack certification requires a direct system bootstrap, a
# finite callback and plain provider fields. No parent handle or custom drop.
pub class SpikeSpare:
    blocks: list[spike_alloc.ByteBlock]
    label: i64
    fail_at: i64
    calls: i64

    pub def allocate(self: &mut SpikeSpare, request: &spike_alloc.Layout) -> Result[spike_alloc.ByteBlock, AllocError]:
        if self.calls == i64.MAX:
            return Err(AllocError.CapacityOverflow)
        unchecked:
            self.calls += 1
        if self.calls == self.fail_at or request.size() > 4096 or request.alignment() > 64 or len(self.blocks) == 0:
            print(0).unwrap()
            return Err(AllocError.OutOfMemory)
        print(self.label).unwrap()
        self.blocks.pop().ok_or(AllocError.OutOfMemory)

    pub def release(self: &mut SpikeSpare, block: spike_alloc.ByteBlock) -> ():
        unchecked:
            print(-self.label).unwrap()
        drop(block)

def spike_spare_block(layout: &spike_alloc.Layout) -> Result[spike_alloc.ByteBlock, AllocError]:
    spike_alloc.system().block(layout)

def spike_register(state: SpikeSpare) -> Result[spike_alloc.Allocator, spike_alloc.RegistrationError[SpikeSpare]]:
    spike_alloc.allocator(&spike_alloc.system(), state)

def spike_spare(label: i64, fail_at: i64) -> Result[spike_alloc.Allocator, AllocError]:
    mut blocks = list[spike_alloc.ByteBlock].with_capacity(32)?
    for i in range(32):
        size = unchecked:
            4096 + i
        blocks.append(spike_spare_block(&spike_alloc.layout(size, 64).unwrap())?)?
    match spike_register(SpikeSpare(blocks, label, fail_at, 0)):
        case Ok(arena):
            Ok(arena)
        case Err(spike_alloc.RegistrationError.Allocation(original, error)):
            drop(original)
            Err(error)
        case Err(spike_alloc.RegistrationError.UnsupportedContext(original)):
            drop(original)
            Err(AllocError.OutOfMemory)
