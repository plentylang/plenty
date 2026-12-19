# Keep the operand alive through a refused copy and drop it on either exit.
# The driver resolves this private operation only in the generated helper.
def spike_promote[T](parent: &storage_api.Allocator, value: T) -> Result[T, AllocError]:
    spike_rebuild[T](parent, &value)

pub class SpikeBump:
    region: storage_api.ByteBlock

    pub def allocate(self: &mut SpikeBump, request: &storage_api.Layout) -> Result[storage_api.ByteBlock, AllocError]:
        size = request.size()
        alignment = request.alignment()
        length = self.region.len()
        if size > length or alignment > 64:
            return Err(AllocError.OutOfMemory)
        # Nonnegative difference, power-of-two alignment and a 64-aligned base.
        start = unchecked:
            (length - size) // alignment * alignment
        Ok(self.region.split_off(start))

    pub def release(self: &mut SpikeBump, block: storage_api.ByteBlock) -> ():
        drop(block)

def spike_bump(parent: &storage_api.Allocator, size: i64) -> Result[storage_api.Allocator, AllocError]:
    request = match storage_api.layout(size, 64):
        case Ok(layout):
            layout
        case Err(_):
            return Err(AllocError.CapacityOverflow)
    region = parent.block(&request)?
    match storage_api.allocator(parent, SpikeBump(region)):
        case Ok(arena):
            Ok(arena)
        case Err(storage_api.RegistrationError.Allocation(original, error)):
            drop(original)
            Err(error)
        case Err(storage_api.RegistrationError.UnsupportedContext(original)):
            drop(original)
            Err(AllocError.OutOfMemory)

# Give concurrent grants distinguishable extents. The runner checks uniqueness
# while live, before counting a release. No address or header is exposed.
pub class SpikeTrace:
    parent: storage_api.Allocator
    label: str
    fail_at: i64
    calls: i64

    pub def allocate(self: &mut SpikeTrace, request: &storage_api.Layout) -> Result[storage_api.ByteBlock, AllocError]:
        if self.calls == i64.MAX or request.size() > i64.MAX - 128:
            return Err(AllocError.CapacityOverflow)
        unchecked:
            self.calls += 1
        if self.fail_at == self.calls:
            print("refuse", self.label, self.calls).unwrap()
            return Err(AllocError.OutOfMemory)
        size = unchecked:
            (request.size() // 64 + 1) * 64 + self.calls % 64
        layout = storage_api.layout(size, request.alignment()).unwrap()
        block = self.parent.block(&layout)?
        print("grant", self.label, self.calls, request.size(), block.len()).unwrap()
        Ok(block)

    pub def release(self: &mut SpikeTrace, block: storage_api.ByteBlock) -> ():
        print("free", self.label, block.len()).unwrap()
        drop(block)

    def __del__(self) -> ():
        match print("destroy", self.label):
            case _:
                pass

def spike_trace(parent: &storage_api.Allocator, label: str, fail_at: i64) -> Result[storage_api.Allocator, AllocError]:
    # Registration failure also drops the trace state. Give the harness
    # an opening event even if this provider never makes its first grant.
    print("create", label).unwrap()
    match storage_api.allocator(parent, SpikeTrace(parent.share(), label, fail_at, 0)):
        case Ok(arena):
            Ok(arena)
        case Err(storage_api.RegistrationError.Allocation(original, error)):
            drop(original)
            Err(error)
        case Err(storage_api.RegistrationError.UnsupportedContext(original)):
            drop(original)
            Err(AllocError.OutOfMemory)

# Serialization stack certification requires a direct system bootstrap, a
# finite callback and plain provider fields. No parent handle or custom drop.
pub class SpikeSpare:
    blocks: list[storage_api.ByteBlock]
    label: i64
    fail_at: i64
    calls: i64

    pub def allocate(self: &mut SpikeSpare, request: &storage_api.Layout) -> Result[storage_api.ByteBlock, AllocError]:
        if self.calls == i64.MAX:
            return Err(AllocError.CapacityOverflow)
        unchecked:
            self.calls += 1
        if self.calls == self.fail_at or request.size() > 4096 or request.alignment() > 64 or len(self.blocks) == 0:
            print(0).unwrap()
            return Err(AllocError.OutOfMemory)
        print(self.label).unwrap()
        self.blocks.pop().ok_or(AllocError.OutOfMemory)

    pub def release(self: &mut SpikeSpare, block: storage_api.ByteBlock) -> ():
        unchecked:
            print(-self.label).unwrap()
        drop(block)

def spike_spare_block(layout: &storage_api.Layout) -> Result[storage_api.ByteBlock, AllocError]:
    storage_api.system().block(layout)

def spike_register(state: SpikeSpare) -> Result[storage_api.Allocator, storage_api.RegistrationError[SpikeSpare]]:
    storage_api.allocator(&storage_api.system(), state)

def spike_spare(label: i64, fail_at: i64) -> Result[storage_api.Allocator, AllocError]:
    mut blocks = list[storage_api.ByteBlock].with_capacity(32)?
    for i in range(32):
        size = unchecked:
            4096 + i
        blocks.append(spike_spare_block(&storage_api.layout(size, 64).unwrap())?)?
    match spike_register(SpikeSpare(blocks, label, fail_at, 0)):
        case Ok(arena):
            Ok(arena)
        case Err(storage_api.RegistrationError.Allocation(original, error)):
            drop(original)
            Err(error)
        case Err(storage_api.RegistrationError.UnsupportedContext(original)):
            drop(original)
            Err(AllocError.OutOfMemory)
