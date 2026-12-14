//! 手写的 CoreAudio / dispatch / Blocks 声明：只有用得到的这几个，免得为了它们拉一整套绑定进来。
//! 常量照 SDK 里的 `CoreAudio/AudioHardware*.h` 抄（四个字符拼成的编号）。

use std::ffi::{c_char, c_void};

pub type OSStatus = i32;
pub type AudioObjectID = u32;
pub type AudioObjectPropertySelector = u32;
pub type AudioObjectPropertyScope = u32;
pub type AudioObjectPropertyElement = u32;

pub const NO_ERR: OSStatus = 0;

/// 把 `'glob'` 这样的四字符常量拼成数字（和 C 的多字符字面量一样，高位在前）。
const fn fourcc(code: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*code)
}

pub const K_AUDIO_OBJECT_SYSTEM_OBJECT: AudioObjectID = 1;

pub const K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL: AudioObjectPropertyScope = fourcc(b"glob");
pub const K_AUDIO_OBJECT_PROPERTY_SCOPE_INPUT: AudioObjectPropertyScope = fourcc(b"inpt");
pub const K_AUDIO_OBJECT_PROPERTY_SCOPE_OUTPUT: AudioObjectPropertyScope = fourcc(b"outp");
pub const K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN: AudioObjectPropertyElement = 0;

pub const K_AUDIO_HARDWARE_PROPERTY_DEVICES: AudioObjectPropertySelector = fourcc(b"dev#");
pub const K_AUDIO_HARDWARE_PROPERTY_DEFAULT_OUTPUT_DEVICE: AudioObjectPropertySelector =
    fourcc(b"dOut");
/// macOS 14.2 才有
pub const K_AUDIO_HARDWARE_PROPERTY_PROCESS_OBJECT_LIST: AudioObjectPropertySelector =
    fourcc(b"prs#");

pub const K_AUDIO_DEVICE_PROPERTY_DEVICE_IS_RUNNING_SOMEWHERE: AudioObjectPropertySelector =
    fourcc(b"gone");
pub const K_AUDIO_DEVICE_PROPERTY_STREAMS: AudioObjectPropertySelector = fourcc(b"stm#");

pub const K_AUDIO_PROCESS_PROPERTY_PID: AudioObjectPropertySelector = fourcc(b"ppid");
pub const K_AUDIO_PROCESS_PROPERTY_DEVICES: AudioObjectPropertySelector = fourcc(b"pdv#");
pub const K_AUDIO_PROCESS_PROPERTY_IS_RUNNING_INPUT: AudioObjectPropertySelector = fourcc(b"piri");
pub const K_AUDIO_PROCESS_PROPERTY_IS_RUNNING_OUTPUT: AudioObjectPropertySelector = fourcc(b"piro");

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AudioObjectPropertyAddress {
    pub selector: AudioObjectPropertySelector,
    pub scope: AudioObjectPropertyScope,
    pub element: AudioObjectPropertyElement,
}

/// `dispatch_queue_t`（不透明的指针）
pub type DispatchQueue = *mut c_void;

#[link(name = "CoreAudio", kind = "framework")]
extern "C" {
    pub fn AudioObjectHasProperty(
        object: AudioObjectID,
        address: *const AudioObjectPropertyAddress,
    ) -> u8;
    pub fn AudioObjectGetPropertyDataSize(
        object: AudioObjectID,
        address: *const AudioObjectPropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        out_size: *mut u32,
    ) -> OSStatus;
    pub fn AudioObjectGetPropertyData(
        object: AudioObjectID,
        address: *const AudioObjectPropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        io_size: *mut u32,
        out_data: *mut c_void,
    ) -> OSStatus;
    /// `listener` 是一个 `AudioObjectPropertyListenerBlock`（Objective-C 的 block），见下面的 [`ListenerBlock`]。
    pub fn AudioObjectAddPropertyListenerBlock(
        object: AudioObjectID,
        address: *const AudioObjectPropertyAddress,
        queue: DispatchQueue,
        listener: *const ListenerBlock,
    ) -> OSStatus;
}

// libdispatch 和 Blocks 运行时都在 libSystem 里，不用另外链接
extern "C" {
    /// `attr` 传空指针就是 `DISPATCH_QUEUE_SERIAL`
    pub fn dispatch_queue_create(label: *const c_char, attr: *mut c_void) -> DispatchQueue;
    static _NSConcreteGlobalBlock: c_void;
}

// ───────────── 不捕获任何东西的全局 block ─────────────
//
// C 里写 `^(UInt32 count, const AudioObjectPropertyAddress *addresses) { … }`、又不捕获变量时，
// clang 生成的就是一个放在常量区的「全局 block」：下面这几样照它的布局一模一样地摆出来。
// 全局 block 被 Block_copy / Block_release 时什么也不做，所以放在只读的 static 里就行。

const BLOCK_IS_GLOBAL: i32 = 1 << 28;
const BLOCK_HAS_SIGNATURE: i32 = 1 << 30;

/// block 被调用时执行的函数：第一个参数是 block 自己，后面才是 block 的参数。
pub type ListenerInvoke =
    unsafe extern "C" fn(*const ListenerBlock, u32, *const AudioObjectPropertyAddress);

#[repr(C)]
pub struct BlockDescriptor {
    reserved: usize,
    size: usize,
    signature: *const c_char,
    layout: *const c_char,
}

#[repr(C)]
pub struct ListenerBlock {
    isa: *const c_void,
    flags: i32,
    reserved: i32,
    invoke: ListenerInvoke,
    descriptor: *const BlockDescriptor,
}

// 里面只有指向常量的指针，从不修改：多个线程同时读没问题
unsafe impl Sync for BlockDescriptor {}
unsafe impl Sync for ListenerBlock {}

/// 和 clang 给 `void (^)(UInt32, const AudioObjectPropertyAddress *)` 生成的类型编码一样
pub static LISTENER_DESCRIPTOR: BlockDescriptor = BlockDescriptor {
    reserved: 0,
    size: std::mem::size_of::<ListenerBlock>(),
    signature: c"v20@?0I8r^{AudioObjectPropertyAddress=III}12".as_ptr(),
    layout: std::ptr::null(),
};

/// 摆出一个不捕获任何东西的全局 block。
pub const fn global_listener_block(invoke: ListenerInvoke) -> ListenerBlock {
    ListenerBlock {
        isa: &raw const _NSConcreteGlobalBlock,
        flags: BLOCK_IS_GLOBAL | BLOCK_HAS_SIGNATURE,
        reserved: 0,
        invoke,
        descriptor: &LISTENER_DESCRIPTOR,
    }
}
