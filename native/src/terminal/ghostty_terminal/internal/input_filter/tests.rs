use super::*;
use proptest::prelude::*;

fn filter(data: &[u8]) -> (Vec<u8>, Vec<Vec<u8>>) {
    let filtered = filter_input(
        data,
        MediaCapabilities {
            shared_memory: false,
            temp_dir: None,
        },
    );
    (filtered.payload.into_owned(), filtered.responses)
}

/// 过滤一帧并取清屏序列：返回（载荷，清屏列表）。
fn filter_clears(data: &[u8]) -> (Vec<u8>, Vec<Clear>) {
    let filtered = filter_input(
        data,
        MediaCapabilities {
            shared_memory: false,
            temp_dir: None,
        },
    );
    (filtered.payload.into_owned(), filtered.clears)
}

#[test]
fn erase_display_is_reported_with_its_offset() {
    let (payload, clears) = filter_clears(b"text\x1b[H\x1b[2Jmore");
    assert_eq!(payload, b"text\x1b[H\x1b[2Jmore", "清屏序列原样透传");
    assert_eq!(
        clears,
        [Clear {
            offset: 7,
            kind: ClearKind::Display,
        }],
        "ED2 必须被标出，且位置指向序列起点"
    );
}

#[test]
fn erase_scrollback_is_reported() {
    let (_, clears) = filter_clears(b"\x1b[3J");
    assert_eq!(
        clears,
        [Clear {
            offset: 0,
            kind: ClearKind::Scrollback,
        }],
        "ED3 必须被标出"
    );
}

#[test]
fn kitty_scroll_complete_erase_counts_as_erase_display() {
    let (_, clears) = filter_clears(b"\x1b[22J");
    assert_eq!(
        clears,
        [Clear {
            offset: 0,
            kind: ClearKind::Display,
        }],
        "kitty 扩展的 22 与 ED2 同样清活动区"
    );
}

#[test]
fn protected_erase_display_is_reported() {
    let (_, clears) = filter_clears(b"\x1b[?2J");
    assert_eq!(
        clears,
        [Clear {
            offset: 0,
            kind: ClearKind::Display,
        }],
        "受保护的清屏同样清活动区与图像放置"
    );
}

#[test]
fn partial_erase_modes_are_not_reported() {
    // ED0（清到行尾）与 ED1（清到行首）不动整屏，上游也不撤下图像放置。
    let (_, clears) = filter_clears(b"\x1b[0J\x1b[1J");
    assert!(clears.is_empty(), "局部清屏不得触发撤下");
}

#[test]
fn erase_with_space_before_final_is_not_reported() {
    // `CSI 2 SP J` 的中间字节不是私有前缀，上游整条忽略。
    let (_, clears) = filter_clears(b"\x1b[2 J");
    assert!(clears.is_empty(), "上游忽略的清屏不得触发撤下");
}

/// 子参数（真彩色 SGR 的 `:`）之后的同块清屏仍必须被标出。
///
/// 回归背景：解析器遇到 `:` 曾直接返回「不完整」，调用方把整块剩余字节透传后
/// 停止扫描——同块的 ED2/ED3 标记与 Kitty 探测全部漏判，图像在清屏后复活。
#[test]
fn clears_after_a_colon_csi_are_still_reported() {
    let (payload, clears) = filter_clears(b"\x1b[38:2::255:0:0m\x1b[2J");
    assert_eq!(payload, b"\x1b[38:2::255:0:0m\x1b[2J", "SGR 原样透传");
    assert_eq!(
        clears,
        [Clear {
            offset: 16,
            kind: ClearKind::Display,
        }],
        "冒号子参数不得让扫描停下"
    );
}

/// 上游会整条忽略的 CSI（中间字节后又出现数字）同样不得让扫描停下。
#[test]
fn clears_after_an_upstream_ignored_csi_are_still_reported() {
    let (_, clears) = filter_clears(b"\x1b[1 2J\x1b[3J");
    assert_eq!(
        clears,
        [Clear {
            offset: 6,
            kind: ClearKind::Scrollback,
        }],
        "被上游忽略的序列之后，清回滚仍必须被标出"
    );
}

/// 字符串内的裸 ESC 在上游即中止字符串：其后的清屏必须照常标记，
/// 不能被当作字符串内容吞掉。
#[test]
fn a_clear_after_an_aborted_osc_is_reported() {
    let (_, clears) = filter_clears(b"\x1b]0;title\x1b[3J");
    assert_eq!(
        clears,
        [Clear {
            offset: 9,
            kind: ClearKind::Scrollback,
        }],
        "ESC 中止 OSC 后，清回滚仍必须被标出"
    );
}

/// 连写的两个 ESC 不得让扫描失步：第二个 ESC 是 `ESC [ 3 J` 的开头。
#[test]
fn a_clear_after_a_doubled_escape_is_reported() {
    let (payload, clears) = filter_clears(b"\x1b\x1b[3J");
    assert_eq!(payload, b"\x1b\x1b[3J", "字节原样透传");
    assert_eq!(
        clears,
        [Clear {
            offset: 1,
            kind: ClearKind::Scrollback,
        }],
        "ESC ESC 之后的清回滚仍必须被标出"
    );
}

/// 连写 ESC 跨块拆分：第二块里的 `[3J` 仍必须被认出。
#[test]
fn a_doubled_escape_split_across_blocks_still_reports_the_clear() {
    let capabilities = MediaCapabilities {
        shared_memory: false,
        temp_dir: None,
    };
    let first = filter_input(b"\x1b\x1b", capabilities);
    assert_eq!(first.payload.as_ref(), b"", "块尾 ESC 不得先行透传");
    assert_eq!(
        first.carry.as_ref(),
        b"\x1b",
        "连续 ESC 只保留最后一个参与下一块判定"
    );

    let joined = [first.carry.as_ref(), b"[3J"].concat();
    let second = filter_input(&joined, capabilities);
    assert_eq!(
        second.clears,
        [Clear {
            offset: 0,
            kind: ClearKind::Scrollback,
        }],
        "跨块拼回的 ED3 必须被标出"
    );
}

/// 块尾 ESC 连发的 carry 必须有界：整块全是 ESC、且连续多块如此时，
/// carry 恒为单个 ESC，不得跨块累积；拼回后的清屏与 OSC 52 读取
/// 判定不受折叠影响（被吞序列前不得残留 ESC）。
#[test]
fn trailing_escape_run_carry_is_bounded_across_blocks() {
    let capabilities = MediaCapabilities {
        shared_memory: false,
        temp_dir: None,
    };
    let flood = vec![0x1b; 8192];
    let mut carry: Vec<u8> = Vec::new();
    for _ in 0..4 {
        let joined = [carry.as_slice(), flood.as_slice()].concat();
        let filtered = filter_input(&joined, capabilities);
        assert!(filtered.payload.is_empty(), "ESC 连发不得透传");
        assert_eq!(filtered.carry.as_ref(), b"\x1b", "carry 恒为单个 ESC");
        carry = filtered.carry.into_owned();
    }

    let joined = [carry.as_slice(), b"[3J"].concat();
    let second = filter_input(&joined, capabilities);
    assert_eq!(second.payload.as_ref(), b"\x1b[3J");
    assert_eq!(
        second.clears,
        [Clear {
            offset: 0,
            kind: ClearKind::Scrollback,
        }],
        "折叠后跨块拼回的 ED3 仍必须被标出"
    );

    // ESC 连发后跨块到达 OSC 52 读取：读取被吞且不残留 ESC，
    // 否则后续文本会被上游当作转义序列。
    let (payload, reads) = filter_chunks(&[b"\x1b\x1b\x1b", b"]52;c;?\x07after"]);
    assert_eq!(reads, ["c"]);
    assert_eq!(payload, b"after", "被吞的读取请求前不得残留 ESC");
}

/// 中止的 Kitty APC 已见部分透传，其后的清屏继续扫描。
#[test]
fn a_clear_after_an_aborted_kitty_apc_is_reported() {
    let (payload, clears) = filter_clears(b"\x1b_Gi=1\x1b[3J");
    assert_eq!(payload, b"\x1b_Gi=1\x1b[3J", "中止的 APC 字节原样透传");
    assert_eq!(
        clears,
        [Clear {
            offset: 6,
            kind: ClearKind::Scrollback,
        }],
        "APC 中止后，清回滚仍必须被标出"
    );
}

/// 清屏序列被读边界切开时不得漏标：CSI 前缀跨块时扣留，拼回后照常判定。
#[test]
fn a_csi_split_across_blocks_still_reports_the_clear() {
    let capabilities = MediaCapabilities {
        shared_memory: false,
        temp_dir: None,
    };
    let first = filter_input(b"text\x1b[2", capabilities);
    assert_eq!(
        first.carry.as_ref(),
        b"\x1b[2",
        "不完整的 CSI 必须扣留到下一块"
    );

    let joined = [first.carry.as_ref(), b"Jmore"].concat();
    let second = filter_input(&joined, capabilities);
    assert_eq!(
        second.clears,
        [Clear {
            offset: 0,
            kind: ClearKind::Display,
        }],
        "拼回后的 ED2 必须被标出"
    );
}

#[test]
fn decape_reset_is_removed() {
    let (payload, responses) = filter(b"before\x1b[*xafter");
    assert_eq!(payload, b"beforeafter", "DECSACE 复位不得到达上游");
    assert!(responses.is_empty());
}

#[test]
fn decape_region_select_is_removed() {
    let (payload, _) = filter(b"\x1b[2*xcontent");
    assert_eq!(payload, b"content", "DECSACE 区域选择同样未实现，必须丢弃");
}

#[test]
fn other_csi_sequences_are_preserved() {
    let (payload, responses) = filter(b"\x1b[31mred\x1b[0m\x1b[2J\x1b[?25l");
    assert_eq!(payload, b"\x1b[31mred\x1b[0m\x1b[2J\x1b[?25l");
    assert!(responses.is_empty());
}

#[test]
fn csi_with_other_intermediate_is_not_decape() {
    // `CSI 1 $ r` 是 DECCARA（上游同样未实现，但那不是本次处理范围，
    // 不得把它当 DECSACE 误吞——它仍要到达上游）。
    let (payload, _) = filter(b"\x1b[1;2;3;4;5$rX");
    assert_eq!(payload, b"\x1b[1;2;3;4;5$rX");
}

#[test]
fn decape_after_an_escape_inside_osc_is_filtered_like_upstream() {
    // 上游解析器把字符串内的 ESC 当作终止（转到 escape 态）：其后的 `ESC[*x`
    // 是真正的 DECSACE，必须照常过滤；它不再是 OSC 内容。
    let (payload, _) = filter(b"\x1b]0;title \x1b[*x still title\x07after");
    assert_eq!(payload, b"\x1b]0;title  still title\x07after");
}

#[test]
fn incomplete_csi_at_chunk_end_is_carried() {
    // 不完整的 CSI 扣留到下一块，清屏序列被读边界切开时才不会漏标。
    let capabilities = MediaCapabilities {
        shared_memory: false,
        temp_dir: None,
    };
    let filtered = filter_input(b"text\x1b[2*", capabilities);
    assert_eq!(filtered.payload.as_ref(), b"text");
    assert_eq!(filtered.carry.as_ref(), b"\x1b[2*");
}

/// 超长数字参数不得让整帧解析崩掉：参数位数不受限，裸算在 debug 构建下溢出即
/// panic（debug 构建正是用户安装的形态）。饱和后参数不再是任何清屏参数，
/// 序列原样透传。
#[test]
fn oversized_csi_parameter_does_not_overflow() {
    let (payload, clears) = filter_clears(b"text\x1b[99999999999999999999Jtail");
    assert_eq!(
        payload, b"text\x1b[99999999999999999999Jtail",
        "超长参数既不得崩掉也不得被当成清屏"
    );
    assert!(
        clears.is_empty(),
        "超长参数不匹配任何清屏参数，不得误报清屏"
    );
}

/// 块尾未结束的 APC 不再透传：半条探测漏给上游就是两条 `W/kitty_gfx`。
/// 这里只断言它被扣留且不凭空应答，拼接后的判定见
/// `split_kitty_probe_is_held_until_the_next_chunk`。
#[test]
fn incomplete_kitty_apc_at_chunk_end_is_held() {
    let sequence = b"\x1b_Ga=q,i=3,t=s;AAAA";
    let filtered = filter_input(
        sequence,
        MediaCapabilities {
            shared_memory: false,
            temp_dir: None,
        },
    );
    assert!(filtered.payload.is_empty());
    assert_eq!(filtered.carry.as_ref(), sequence);
    assert!(
        filtered.responses.is_empty(),
        "半条 APC 未到达本层判定，应答不得凭空生成"
    );
}

#[test]
fn direct_medium_probe_is_passed_to_upstream() {
    let (payload, responses) = filter(b"\x1b_Ga=q,i=1,t=d,f=24,s=1,v=1;MTIz\x1b\\");
    assert_eq!(payload, b"\x1b_Ga=q,i=1,t=d,f=24,s=1,v=1;MTIz\x1b\\");
    assert!(responses.is_empty());
}

#[test]
fn feature_query_echoes_supported_keys_only() {
    let (payload, responses) = filter(b"\x1b_Ga=q,i=31,e=T,U=1,C=1,f=8,X=2\x1b\\");
    assert!(payload.is_empty());
    assert_eq!(
        responses,
        [b"\x1b_Gi=31,e=T,U=1,C=1;OK\x1b\\".to_vec()],
        "索引色与放置偏移不支持，不得回显"
    );
}

#[test]
fn shared_memory_probe_is_answered_by_this_layer() {
    let (payload, responses) = filter(b"\x1b_Ga=q,i=3,t=s;AAAA\x1b\\");
    assert!(payload.is_empty(), "本层代答的探测命令不得到达上游");
    assert_eq!(
        responses,
        [b"\x1b_Gi=3;EINVAL: unsupported medium\x1b\\".to_vec()],
        "应答必须与上游格式逐字节一致，否则客户端回退失败"
    );
}

/// kitty 规范里「查询可用传输介质」的示例省略 `a`，而上游按 `t` 处理缺省动作：
/// 这类探测必须与本层已覆盖的显式 `a=t` 同等代答，否则上游会为它记一条
/// `erroneous kitty graphics response`（真机 logcat 的唯一来源）。
#[test]
fn shared_memory_probe_without_action_is_answered_by_this_layer() {
    let (payload, responses) = filter(b"\x1b_Gi=31,s=1,v=1,t=s;AAAA\x1b\\");
    assert!(payload.is_empty(), "本层代答的探测命令不得到达上游");
    assert_eq!(
        responses,
        [b"\x1b_Gi=31;EINVAL: unsupported medium\x1b\\".to_vec()],
        "缺省动作按上游语义就是 transmit，应答必须与显式 a=t 一致"
    );
}

/// 静默等级 ≥2 时不得回包：上游把除 0、1 之外的值一律当「不回包」。
#[test]
fn quiet_level_above_two_suppresses_the_error_response() {
    let (payload, responses) = filter(b"\x1b_Ga=q,i=3,t=s,q=3;AAAA\x1b\\");
    assert!(payload.is_empty(), "本层代答的探测命令不得到达上游");
    assert!(
        responses.is_empty(),
        "q=3 与 q=2 同样静默：上游除 0、1 外一律不回包"
    );
}

/// 缺省动作 + 能服务的介质仍须交回上游：那是真实传输，拦下图像就传不过来。
#[test]
fn shared_memory_probe_without_action_is_passed_when_shared_memory_is_available() {
    let filtered = filter_input(
        b"\x1b_Gi=31,s=1,v=1,t=s;AAAA\x1b\\",
        MediaCapabilities {
            shared_memory: true,
            temp_dir: None,
        },
    );
    assert_eq!(
        filtered.payload.as_ref(),
        b"\x1b_Gi=31,s=1,v=1,t=s;AAAA\x1b\\"
    );
    assert!(filtered.responses.is_empty());
}

#[test]
fn shared_memory_probe_is_answered_when_shared_memory_is_available() {
    let filtered = filter_input(
        b"\x1b_Ga=q,i=3,t=s;AAAA\x1b\\",
        MediaCapabilities {
            shared_memory: true,
            temp_dir: None,
        },
    );
    assert_eq!(filtered.payload.as_ref(), b"\x1b_Ga=q,i=3,t=s;AAAA\x1b\\");
    assert!(filtered.responses.is_empty());
}

/// 文件介质探测同样可能省略 `a`：缺省动作 + 打不开的路径必须由本层代答。
#[test]
fn file_probe_without_action_is_answered_by_this_layer() {
    let (payload, responses) = filter(b"\x1b_Gi=2,t=f;L2RlZmluaXRlbHkvbm90L2hlcmUucG5n\x1b\\");
    assert!(payload.is_empty());
    assert_eq!(
        responses,
        [b"\x1b_Gi=2;EINVAL: invalid data\x1b\\".to_vec()]
    );
}

#[test]
fn file_probe_with_missing_file_is_answered_by_this_layer() {
    // 载荷是 base64 编码的路径("/definitely/not/here.png")。
    let (payload, responses) = filter(b"\x1b_Ga=q,i=2,t=f;L2RlZmluaXRlbHkvbm90L2hlcmUucG5n\x1b\\");
    assert!(payload.is_empty());
    assert_eq!(
        responses,
        [b"\x1b_Gi=2;EINVAL: invalid data\x1b\\".to_vec()]
    );
}

#[test]
fn file_probe_with_existing_file_is_passed_to_upstream() {
    let path = std::env::temp_dir().join("input-filter-probe.txt");
    std::fs::write(&path, b"probe").expect("create probe file");
    let encoded = BASE64.encode(path.to_str().expect("temp dir is UTF-8"));
    let sequence = format!("\x1b_Ga=q,i=4,t=t;{encoded}\x1b\\");
    let (payload, responses) = filter(sequence.as_bytes());
    let _ = std::fs::remove_file(&path);
    assert_eq!(payload, sequence.as_bytes());
    assert!(responses.is_empty());
}

/// 客户端的能力探测把路径长度当成了数据长度：文件只有 3 字节，上游按声明
/// 长度读必然读不满，先记一条警告再回错误应答。本层按上游的错误语义代答，
/// 终端行为不变而日志不再有探测噪声。
#[test]
fn file_probe_shorter_than_declared_length_is_answered_by_this_layer() {
    let path = std::env::temp_dir().join("input-filter-short-probe.bin");
    std::fs::write(&path, [1u8, 2, 3]).expect("create probe file");
    let encoded = BASE64.encode(path.to_str().expect("temp dir is UTF-8"));
    let sequence = format!("\x1b_Ga=q,i=5,t=f,S=64;{encoded}\x1b\\");
    let (payload, responses) = filter(sequence.as_bytes());
    let _ = std::fs::remove_file(&path);
    assert!(payload.is_empty(), "本层代答的探测命令不得到达上游");
    assert_eq!(
        responses,
        [b"\x1b_Gi=5;EINVAL: invalid data\x1b\\".to_vec()],
        "读不满时上游回的就是这条错误应答"
    );
}

/// 声明长度与文件等长时必须交回上游：真实传输正是这条路，拦下它图像就传不过来。
#[test]
fn file_probe_matching_the_declared_length_is_passed_to_upstream() {
    let path = std::env::temp_dir().join("input-filter-exact-probe.bin");
    std::fs::write(&path, [1u8, 2, 3, 4, 5]).expect("create probe file");
    let encoded = BASE64.encode(path.to_str().expect("temp dir is UTF-8"));
    let sequence = format!("\x1b_Ga=q,i=6,t=f,S=5;{encoded}\x1b\\");
    let (payload, responses) = filter(sequence.as_bytes());
    let _ = std::fs::remove_file(&path);
    assert_eq!(payload, sequence.as_bytes());
    assert!(responses.is_empty());
}

/// 偏移也要算进所需长度：上游先跳到偏移再读声明长度，文件不够长就读不满。
#[test]
fn file_probe_with_offset_needs_the_offset_room() {
    let path = std::env::temp_dir().join("input-filter-offset-probe.bin");
    std::fs::write(&path, [1u8, 2, 3, 4, 5, 6]).expect("create probe file");
    let encoded = BASE64.encode(path.to_str().expect("temp dir is UTF-8"));
    let sequence = format!("\x1b_Ga=q,i=7,t=f,O=3,S=3;{encoded}\x1b\\");
    let (payload, responses) = filter(sequence.as_bytes());
    let _ = std::fs::remove_file(&path);
    assert_eq!(payload, sequence.as_bytes(), "偏移加长度正好等于文件长度");
    assert!(responses.is_empty());
}

/// 偏移加长度超出文件长度时读不满，与没有偏移时同一条错误。
#[test]
fn file_probe_with_offset_past_the_end_is_answered_by_this_layer() {
    let path = std::env::temp_dir().join("input-filter-offset-short-probe.bin");
    std::fs::write(&path, [1u8, 2, 3, 4, 5]).expect("create probe file");
    let encoded = BASE64.encode(path.to_str().expect("temp dir is UTF-8"));
    let sequence = format!("\x1b_Ga=q,i=8,t=f,O=3,S=3;{encoded}\x1b\\");
    let (payload, responses) = filter(sequence.as_bytes());
    let _ = std::fs::remove_file(&path);
    assert!(payload.is_empty());
    assert_eq!(
        responses,
        [b"\x1b_Gi=8;EINVAL: invalid data\x1b\\".to_vec()]
    );
}

/// 临时文件介质：路径在配置的临时目录里、名字带标记时，本层才敢代答——
/// 上游对临时文件另有两判据，不满足时它给的是更具体的错误。
#[test]
fn temp_file_probe_inside_the_configured_temp_dir_is_answered_by_this_layer() {
    let dir = probe_dir_outside_system_temp();
    let path = dir.path().join("kitty-tty-graphics-protocol-inside");
    std::fs::write(&path, [1u8, 2, 3]).expect("create probe file");
    let encoded = BASE64.encode(path.to_str().expect("probe path is UTF-8"));
    let sequence = format!("\x1b_Ga=q,i=9,t=t,S=64;{encoded}\x1b\\");
    let filtered = filter_input(
        sequence.as_bytes(),
        MediaCapabilities {
            shared_memory: false,
            temp_dir: Some(dir.path()),
        },
    );
    assert!(filtered.payload.is_empty());
    assert_eq!(
        filtered.responses,
        [b"\x1b_Gi=9;EINVAL: invalid data\x1b\\".to_vec()]
    );
}

/// 临时文件介质：路径不在任何临时目录里时交回上游，由上游按自己的判据
/// 给出「not in temp dir」那一条——本层不代答它给不出的错误。
#[test]
fn temp_file_probe_outside_every_temp_dir_is_left_to_upstream() {
    let dir = probe_dir_outside_system_temp();
    let path = dir.path().join("kitty-tty-graphics-protocol-outside");
    std::fs::write(&path, [1u8, 2, 3]).expect("create probe file");
    let encoded = BASE64.encode(path.to_str().expect("probe path is UTF-8"));
    let sequence = format!("\x1b_Ga=q,i=10,t=t,S=64;{encoded}\x1b\\");
    let other_directory = dir.path().join("another-dir");
    let filtered = filter_input(
        sequence.as_bytes(),
        MediaCapabilities {
            shared_memory: false,
            temp_dir: Some(&other_directory),
        },
    );
    assert_eq!(filtered.payload, sequence.as_bytes());
    assert!(filtered.responses.is_empty());
}

/// 临时文件介质：路径是符号链接且指向配置目录之外时，上游按规范化后的路径
/// 判「不在临时目录」，本层不得代答。
#[cfg(unix)]
#[test]
fn temp_file_probe_with_symlink_escaping_the_temp_dir_is_left_to_upstream() {
    let outside = probe_dir_outside_system_temp();
    let temp_dir = probe_dir_outside_system_temp();
    let target = outside.path().join("real-target.bin");
    std::fs::write(&target, [1u8, 2, 3]).expect("create probe file");
    let link = temp_dir.path().join("kitty-tty-graphics-protocol-link");
    std::os::unix::fs::symlink(&target, &link).expect("create symlink");
    let encoded = BASE64.encode(link.to_str().expect("probe path is UTF-8"));
    let sequence = format!("\x1b_Ga=q,i=12,t=t,S=64;{encoded}\x1b\\");
    let filtered = filter_input(
        sequence.as_bytes(),
        MediaCapabilities {
            shared_memory: false,
            temp_dir: Some(temp_dir.path()),
        },
    );
    assert_eq!(filtered.payload, sequence.as_bytes());
    assert!(filtered.responses.is_empty());
}

/// 临时文件介质：符号链接指向的文件名不含标记时，上游按规范化后的路径判
/// 「名字不对」，本层不得代答。
#[cfg(unix)]
#[test]
fn temp_file_probe_with_symlink_renamed_outside_is_left_to_upstream() {
    let dir = probe_dir_outside_system_temp();
    let target = dir.path().join("real-target.bin");
    std::fs::write(&target, [1u8, 2, 3]).expect("create probe file");
    let link = dir.path().join("kitty-tty-graphics-protocol-link");
    std::os::unix::fs::symlink(&target, &link).expect("create symlink");
    let encoded = BASE64.encode(link.to_str().expect("probe path is UTF-8"));
    let sequence = format!("\x1b_Ga=q,i=13,t=t,S=64;{encoded}\x1b\\");
    let filtered = filter_input(
        sequence.as_bytes(),
        MediaCapabilities {
            shared_memory: false,
            temp_dir: Some(dir.path()),
        },
    );
    assert_eq!(filtered.payload, sequence.as_bytes());
    assert!(filtered.responses.is_empty());
}

/// 数据长度是 `S`，`s` 是像素宽：把 `s` 当长度会拦下真实传输（宽度常常大于
/// 文件字节数），也会放过上轮的探测噪声（宽度恒为 1，永远「读得满」）。
#[test]
fn file_probe_pixel_width_is_not_treated_as_the_data_size() {
    let path = std::env::temp_dir().join("input-filter-width-probe.bin");
    std::fs::write(&path, [1u8, 2, 3, 4, 5]).expect("create probe file");
    let encoded = BASE64.encode(path.to_str().expect("temp dir is UTF-8"));
    let sequence = format!("\x1b_Ga=q,i=11,t=f,s=100;{encoded}\x1b\\");
    let (payload, responses) = filter(sequence.as_bytes());
    let _ = std::fs::remove_file(&path);
    assert_eq!(
        payload,
        sequence.as_bytes(),
        "没有 `S` 时上游把整个文件读完，本层不得拦下"
    );
    assert!(responses.is_empty());
}

/// 探测文件所在的目录：上游的临时目录判据把 `/tmp` 与 `/dev/shm` 无条件算作
/// 临时目录，「文件在临时目录外」的用例必须避开这两处。构建输出目录、当前
/// 目录、用户主目录依次尝试，取第一个规范化后不在临时目录下的可写目录。
fn probe_dir_outside_system_temp() -> tempfile::TempDir {
    let mut bases = vec![std::path::PathBuf::from(env!("OUT_DIR"))];
    if let Ok(current) = std::env::current_dir() {
        bases.push(current);
    }
    if let Some(home) = std::env::var_os("HOME") {
        bases.push(std::path::PathBuf::from(home));
    }
    for base in bases {
        let Ok(canonical) = std::fs::canonicalize(&base) else {
            continue;
        };
        let Some(canonical) = canonical.to_str() else {
            continue;
        };
        if is_path_in_dir("/tmp", canonical) || is_path_in_dir("/dev/shm", canonical) {
            continue;
        }
        if let Ok(dir) = tempfile::Builder::new()
            .prefix("kitty-graphics-probe-")
            .tempdir_in(canonical)
        {
            return dir;
        }
    }
    panic!("no writable directory outside /tmp and /dev/shm for the kitty temp-file probe");
}

#[test]
fn probe_without_image_id_is_dropped_without_response() {
    // 上游对无 id 的查询报 `EINVAL: image ID required` 且压根不回包：
    // 本层同样吞掉命令且不回包，否则客户端会卡在等应答上。
    let (payload, responses) = filter(b"\x1b_Ga=q,t=s;AAAA\x1b\\");
    assert!(payload.is_empty());
    assert!(responses.is_empty());
}

#[test]
fn probe_with_silent_failures_is_dropped_without_response() {
    let (payload, responses) = filter(b"\x1b_Ga=q,i=7,t=s,q=2;AAAA\x1b\\");
    assert!(payload.is_empty());
    assert!(responses.is_empty(), "`q=2` 时上游也不回失败应答");
}

#[test]
fn probe_with_silent_success_still_answers_failures() {
    let (payload, responses) = filter(b"\x1b_Ga=q,i=8,t=s,q=1;AAAA\x1b\\");
    assert!(payload.is_empty());
    assert_eq!(
        responses,
        [b"\x1b_Gi=8;EINVAL: unsupported medium\x1b\\".to_vec()],
        "`q=1` 只静默成功应答，失败仍要回"
    );
}

#[test]
fn transmit_with_missing_file_is_answered_by_this_layer() {
    // 实际传输（非探测）同样可能因介质不可用而失败，须一并代答。
    let (payload, responses) = filter(b"\x1b_Ga=T,i=9,t=f;L2RlZmluaXRlbHkvbm90L2hlcmUucG5n\x1b\\");
    assert!(payload.is_empty());
    assert_eq!(
        responses,
        [b"\x1b_Gi=9;EINVAL: invalid data\x1b\\".to_vec()]
    );
}

#[test]
fn non_query_kitty_commands_are_passed_through() {
    let (payload, responses) = filter(b"\x1b_Ga=p,i=3;OK\x1b\\");
    assert_eq!(payload, b"\x1b_Ga=p,i=3;OK\x1b\\");
    assert!(responses.is_empty());
}

#[test]
fn kitty_apc_followed_by_text_is_split_cleanly() {
    let (payload, responses) = filter(b"\x1b_Ga=q,i=3,t=s;AAAA\x1b\\visible");
    assert_eq!(payload, b"visible");
    assert_eq!(responses.len(), 1);
}

/// 传输动作的失败应答回显图像编号与放置 id（上游的应答格式）。
///
/// 动作必须是传输：查询缺图像 id 时上游压根不编码应答（见
/// [`query_without_image_id_is_dropped_even_with_image_number`]）。
#[test]
fn response_includes_image_number_and_placement_id() {
    let (payload, responses) = filter(b"\x1b_Ga=t,I=13,p=7,t=s;AAAA\x1b\\");
    assert!(payload.is_empty());
    assert_eq!(
        responses,
        [b"\x1b_GI=13,p=7;EINVAL: unsupported medium\x1b\\".to_vec()]
    );
}

/// 探测被 PTY 读边界拆开时，半条 APC 必须扣留到下一块再判定。真机
/// 20:24:16 的两条 `W/kitty_gfx`（`failed to open image file` 与
/// `erroneous kitty graphics response`）正是漏掉的半条探测让上游处理的。
#[test]
fn split_kitty_probe_is_held_until_the_next_chunk() {
    let sequence = b"\x1b_Ga=q,i=2,t=f;L2RlZmluaXRlbHkvbm90L2hlcmUucG5n\x1b\\";
    let split = 12;
    let first = filter_input(
        &sequence[..split],
        MediaCapabilities {
            shared_memory: false,
            temp_dir: None,
        },
    );
    assert!(first.payload.is_empty(), "块尾的半条序列不得透传");
    assert_eq!(first.carry.as_ref(), &sequence[..split]);
    assert!(first.responses.is_empty());

    let mut joined = first.carry.to_vec();
    joined.extend_from_slice(&sequence[split..]);
    let second = filter_input(
        &joined,
        MediaCapabilities {
            shared_memory: false,
            temp_dir: None,
        },
    );
    assert!(second.payload.is_empty());
    assert_eq!(
        second.responses,
        [b"\x1b_Gi=2;EINVAL: invalid data\x1b\\".to_vec()]
    );
    assert!(second.carry.is_empty(), "整条已判定，没有可扣留的尾巴");
}

/// 块尾只剩 `ESC` 或 `ESC _` 时同属「下一块可能正是 `_G` 的后半」，一并扣留；
/// 扣留不影响同一块里之前的普通输出。
#[test]
fn text_before_an_incomplete_apc_is_forwarded_while_the_tail_is_held() {
    let filtered = filter_input(
        b"text\x1b_",
        MediaCapabilities {
            shared_memory: false,
            temp_dir: None,
        },
    );
    assert_eq!(filtered.payload.as_ref(), b"text");
    assert_eq!(filtered.carry.as_ref(), b"\x1b_");
    assert!(filtered.responses.is_empty());
}

/// 超过扣留上限仍未结束的 APC 是 direct 介质的大图：本层从不代答它，
/// 扣留只会把大图推迟到下一块，故原样透传。
#[test]
fn oversized_incomplete_apc_is_forwarded_without_holding() {
    let mut data = b"\x1b_Ga=T,f=100;".to_vec();
    data.extend(std::iter::repeat_n(b'A', KITTY_CARRY_LIMIT));
    let filtered = filter_input(
        &data,
        MediaCapabilities {
            shared_memory: false,
            temp_dir: None,
        },
    );
    assert_eq!(filtered.payload.as_ref(), data.as_slice());
    assert!(filtered.carry.is_empty());
}

#[test]
fn plain_text_without_escape_is_borrowed() {
    let input = b"plain output";
    let filtered = filter_input(
        input,
        MediaCapabilities {
            shared_memory: false,
            temp_dir: None,
        },
    );
    assert!(matches!(filtered.payload, Cow::Borrowed(_)));
    assert!(filtered.responses.is_empty());
}

#[test]
fn control_data_with_unknown_keys_is_ignored() {
    // 特性查询：未知键被忽略；t=s 在无共享内存平台不支持也不回显。
    let (payload, responses) = filter(b"\x1b_Ga=q,e=T,i=5,t=s,Z=1,j=1;AAAA\x1b\\");
    assert!(payload.is_empty());
    // Z 是已知键（回显），j 未在支持集中则不回显。
    assert_eq!(
        responses,
        [b"\x1b_Gi=5,e=T,Z=1;OK\x1b\\".to_vec()]
    );
}

/// 上游在键状态里把 `,` 当普通字节收下，于是 `bogus,t` 是一个多字节键：上游转入
/// 忽略态，**此后的所有键值对**都被忽略（不只是那一对），图像 id 因此缺省，
/// 查询没有可编码的应答——上游与本层都不回包。
#[test]
fn multi_byte_key_makes_the_rest_of_the_control_data_ignored() {
    let (payload, responses) = filter(b"\x1b_Ga=q,bogus,t=s,i=6;AAAA\x1b\\");
    assert!(payload.is_empty());
    assert!(responses.is_empty());
}

/// 值超过 11 字节时上游的值缓冲溢出，整对被忽略，且此后的键值对同样被忽略：
/// 图像 id 因此缺省，查询没有可编码的应答——上游与本层都不回包。
#[test]
fn oversized_control_value_makes_the_rest_ignored() {
    let (payload, responses) = filter(b"\x1b_Ga=q,i=123456789012,t=s;AAAA\x1b\\");
    assert!(payload.is_empty());
    assert!(responses.is_empty());
}

/// 载荷不是合法 base64 时上游在解析阶段就判整条命令无效：既不执行也不回应答。
/// 本层同样丢弃，且不留上游那两条协议错误日志。
#[test]
fn invalid_base64_payload_is_dropped_without_response() {
    let (payload, responses) = filter(b"\x1b_Ga=q,i=5,t=f;/ZGVmaW5pdGVseS9ub3QvaGVyZS5wbmc=\x1b\\");
    assert!(payload.is_empty());
    assert!(responses.is_empty());
}

/// 查询缺图像 id 时上游先报 id 缺失（与介质无关），但那条错误的应答没有图像 id
/// 与图像编号，上游压根不编码它——客户端收不到任何字节。
#[test]
fn query_without_image_id_is_dropped_even_with_image_number() {
    let (payload, responses) = filter(b"\x1b_Ga=q,I=13,p=7,t=s;AAAA\x1b\\");
    assert!(payload.is_empty());
    assert!(responses.is_empty());
}

/// 图像 id 与图像编号同时给出时上游在动作分流之前先判互斥：回互斥错误，
/// 根本走不到介质判据。
#[test]
fn image_id_and_number_are_mutually_exclusive() {
    let (payload, responses) = filter(b"\x1b_Ga=q,i=1,I=2,t=s;AAAA\x1b\\");
    assert!(payload.is_empty());
    assert_eq!(
        responses,
        [b"\x1b_Gi=1,I=2;EINVAL: image ID and number are mutually exclusive\x1b\\".to_vec()]
    );
}

/// 单字节非数字值取其 ASCII 码（上游 `finishValue` 的口径）。
#[test]
fn single_character_control_value_is_read_as_its_ascii_code() {
    let (payload, responses) = filter(b"\x1b_Ga=q,i=a,t=s;AAAA\x1b\\");
    assert!(payload.is_empty());
    assert_eq!(
        responses,
        [b"\x1b_Gi=97;EINVAL: unsupported medium\x1b\\".to_vec()]
    );
}

/// 上游应答收集器：`vt_write` 的回写回调把字节追加进来。
struct ResponseSink(std::sync::Arc<std::sync::Mutex<Vec<Vec<u8>>>>);

impl libghostty_vt::effect::OnPtyWrite for ResponseSink {
    fn on_pty_write<'t>(&mut self, _terminal: &'t libghostty_vt::TerminalView<'_>, data: &'t [u8]) {
        if let Ok(mut guard) = self.0.lock() {
            guard.push(data.to_vec());
        }
    }
}

/// 直接用上游终端跑一串 Kitty APC，收走上游给客户端的应答字节。
///
/// 必须绕开本仓的 `GhosttyTerminal`：它内部就跑着本层的输入过滤，拿它的应答
/// 当「上游应答」等于自己跟自己比——那种比法永远成立，查不出任何偏差。
fn upstream_responses(sequence: &[u8]) -> Vec<Vec<u8>> {
    let mut terminal = libghostty_vt::Terminal::new(20, 5).expect("上游终端");
    terminal
        .set_kitty_image_storage_limit(Some(1024 * 1024))
        .expect("kitty 存储上限");
    terminal
        .allow_kitty_image_from_file(true)
        .expect("文件介质");
    terminal
        .allow_kitty_image_from_shared_mem(true)
        .expect("共享内存介质");
    let responses = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Vec<u8>>::new()));
    terminal
        .register_effects(ResponseSink(std::sync::Arc::clone(&responses)))
        .expect("回调宿主")
        .with_on_pty_write()
        .expect("回写回调");
    terminal.vt_write(sequence);
    let guard = responses.lock().expect("应答缓冲");
    guard.clone()
}

/// 代答层与上游必须给出同一条应答：同一串控制数据分别喂给上游终端与本层，
/// 两边给客户端的字节必须一致——层代答时是层给的应答，层放行时是上游给的，
/// 层丢弃命令时上游也必须不回应答。
fn assert_matches_upstream(sequence: &[u8]) {
    let upstream = upstream_responses(sequence);
    let filtered = filter_input(sequence, MediaCapabilities::platform(None));
    if filtered.payload.as_ref() == sequence {
        // 放行：客户端收到的是上游的应答，本层不得另有代答。
        assert!(filtered.responses.is_empty(), "放行的命令不得另有代答");
        return;
    }
    assert_eq!(filtered.responses, upstream, "代答必须与上游逐字节一致");
}

/// 代答层与上游的应答差分：覆盖控制数据解析的各处口径（十进制值与单字节非
/// 数字值的 ASCII 规则、多字节键与超长值让上游忽略其余键值对、值非法即整条
/// 命令无效、id 与编号互斥、查询缺图像 id、载荷不是合法 base64）。
#[test]
fn answers_are_identical_to_upstream() {
    // 打不开的文件路径（base64）。
    const MISSING: &str = "L2RlZmluaXRlbHkvbm90L2hlcmUucG5n";
    // 多了一个填充位：上游解不开，整条命令无效。
    const BAD_BASE64: &str = "/ZGVmaW5pdGVseS9ub3QvaGVyZS5wbmc=";
    let cases = [
        // 图像 id 按十进制解析。
        "\x1b_Ga=q,i=5,t=f;",
        // 单字节非数字值取 ASCII 码。
        "\x1b_Ga=q,i=a,t=f;",
        // 多字节键让上游忽略此后的键值对。
        "\x1b_Ga=q,xx=1,i=5,t=f;",
        "\x1b_Ga=q,bogus,t=f,i=5;",
        // 超长值同样让上游忽略此后的键值对。
        "\x1b_Ga=q,i=123456789012,t=f;",
        // id 与编号互斥先于介质判据。
        "\x1b_Ga=q,i=1,I=2,t=f;",
        // 查询缺图像 id 时没有可编码的应答。
        "\x1b_Ga=q,I=13,p=7,t=f;",
        "\x1b_Ga=q,t=f;",
        // 值不是合法整数即整条命令无效。
        "\x1b_Ga=q,i=abc,t=f;",
        // 空值同样让整条命令无效。
        "\x1b_Ga=q,i=,t=f;",
        // 传输动作回显编号与放置 id。
        "\x1b_Ga=t,I=13,t=f;",
        // 传输并显示同样按介质判据失败。
        "\x1b_Ga=T,i=9,t=f;",
        // 放置 id 与文件内偏移都要回显或参与判据。
        "\x1b_Ga=q,i=5,p=3,t=f;",
        "\x1b_Ga=q,i=5,O=10,t=f;",
        // 静默等级：q=1 只静默成功，q=2 连失败也不回。
        "\x1b_Ga=q,i=5,q=1,t=f;",
        "\x1b_Ga=q,i=5,q=2,t=f;",
        // 声明长度超出文件实际长度。
        "\x1b_Ga=q,i=5,t=f,S=64;",
    ];
    for prefix in cases {
        let sequence = format!("{prefix}{MISSING}\x1b\\");
        assert_matches_upstream(sequence.as_bytes());
    }
    // 载荷不是合法 base64：上游整条丢弃且不回应答。
    let sequence = format!("\x1b_Ga=q,i=5,t=f;{BAD_BASE64}\x1b\\");
    assert_matches_upstream(sequence.as_bytes());
}

fn filter_chunks(chunks: &[&[u8]]) -> (Vec<u8>, Vec<String>) {
    let capabilities = MediaCapabilities {
        shared_memory: false,
        temp_dir: None,
    };
    let mut carry: Vec<u8> = Vec::new();
    let mut payload = Vec::new();
    let mut reads = Vec::new();
    for chunk in chunks {
        let joined = [carry.as_slice(), *chunk].concat();
        let filtered = filter_input(&joined, capabilities);
        payload.extend_from_slice(&filtered.payload);
        reads.extend(filtered.clipboard_reads);
        carry = filtered.carry.into_owned();
    }
    (payload, reads)
}

#[test]
fn osc52_read_request_is_stripped_and_reported() {
    let (payload, reads) = filter_chunks(&[b"\x1b]52;c;?\x07"]);
    assert_eq!(reads, ["c"]);
    assert!(payload.is_empty(), "读取请求不得到达 VT 解析器");
}

#[test]
fn osc52_read_request_st_terminator() {
    let (payload, reads) = filter_chunks(&[b"\x1b]52;p;?\x1b\\"]);
    assert_eq!(reads, ["p"]);
    assert!(payload.is_empty());
}

#[test]
fn osc52_multiple_read_requests_in_one_block_all_kept() {
    let (payload, reads) = filter_chunks(&[b"\x1b]52;c;?\x07text\x1b]52;p;?\x07"]);
    assert_eq!(reads, ["c", "p"]);
    assert_eq!(payload, b"text");
}

#[test]
fn osc52_read_request_split_across_chunks() {
    let (payload, reads) = filter_chunks(&[b"\x1b]52;c;", b"?\x07"]);
    assert_eq!(reads, ["c"]);
    assert!(payload.is_empty());
}

#[test]
fn doubled_escape_prefix_still_yields_a_read_request() {
    let (payload, reads) = filter_chunks(&[b"\x1b\x1b]52;c;?\x07"]);
    assert_eq!(reads, ["c"]);
    assert!(payload.is_empty(), "重复 ESC 不得残留在透传载荷中");
}

#[test]
fn read_request_after_an_escape_aborted_kitty_apc_is_collected() {
    let input = b"\x1b_Gi=1\x1b]52;c;?\x07payload\x1b\\".as_slice();
    let (payload, reads) = filter_chunks(&[input]);
    assert_eq!(reads, ["c"], "中止 APC 后到达的读取请求必须收割");
    assert_eq!(payload, b"\x1b_Gi=1payload\x1b\\");
}

/// 裸 ESC 按上游语义中止字符串并进入新序列，因此中止后紧随的 `ESC ] 52` 是
/// 真正的地面态读取请求。读取请求被吞掉，其余字节原样透传。
#[test]
fn read_request_after_an_escape_aborted_string_is_collected() {
    for (input, expected_payload) in [
        (
            b"\x1bP1;2;3\x1b]52;c;?\x07payload\x1b\\".as_slice(),
            b"\x1bP1;2;3payload\x1b\\".as_slice(),
        ),
        (
            b"\x1b_sos\x1b]52;c;?\x07\x1b\\".as_slice(),
            b"\x1b_sos\x1b\\".as_slice(),
        ),
        (
            b"\x1b]0;title \x1b]52;c;?\x07 after".as_slice(),
            b"\x1b]0;title  after".as_slice(),
        ),
    ] {
        let (payload, reads) = filter_chunks(&[input]);
        assert_eq!(reads, ["c"], "中止后到达的读取请求必须收割: {input:?}");
        assert_eq!(payload, expected_payload, "其余字节必须原样透传: {input:?}");
    }
}

#[test]
fn real_read_request_after_a_control_string_is_still_collected() {
    let (payload, reads) = filter_chunks(&[b"\x1bPpayload\x1b\\\x1b]52;c;?\x07"]);
    assert_eq!(reads, ["c"]);
    assert_eq!(payload, b"\x1bPpayload\x1b\\");
}

#[test]
fn osc52_selection_rejects_control_bytes() {
    for injected in [b'\r', b'\n', 0x0c, 0xff] {
        let mut input = Vec::from(&b"\x1b]52;c"[..]);
        input.push(injected);
        input.extend_from_slice(b";?\x07");
        let (payload, reads) = filter_chunks(&[&input]);
        assert!(
            reads.is_empty(),
            "控制字节 {injected:#04x} 不得被当作选择器"
        );
        assert_eq!(payload, input, "非读取请求必须整段原样透传");
    }
}

#[test]
fn osc52_oversized_selection_passes_through_unanswered() {
    let mut input = Vec::from(&b"\x1b]52;"[..]);
    input.extend(std::iter::repeat_n(b'x', MAX_SELECTION_BYTES + 8));
    input.extend_from_slice(b";?\x07");
    let (payload, reads) = filter_chunks(&[&input]);
    assert!(reads.is_empty());
    assert_eq!(payload, input, "超限序列必须整段透传");
}

#[test]
fn osc52_write_and_other_oscs_pass_through() {
    for input in [
        b"\x1b]52;c;SGVsbG8=\x07".as_slice(),
        b"\x1b]7;file:///home/user\x07".as_slice(),
        b"\x1b]8;;https://example.com\x07".as_slice(),
    ] {
        let (payload, reads) = filter_chunks(&[input]);
        assert!(reads.is_empty());
        assert_eq!(payload, input);
    }
}

#[test]
fn osc52_question_with_payload_or_short_form_is_not_a_read() {
    for input in [
        b"\x1b]52;c;?abc\x07".as_slice(),
        b"\x1b]52;?\x07".as_slice(),
    ] {
        let (payload, reads) = filter_chunks(&[input]);
        assert!(reads.is_empty());
        assert_eq!(payload, input);
    }
}

#[test]
fn mixed_text_and_read_request() {
    let (payload, reads) = filter_chunks(&[b"before\x1b]52;c;?\x07after"]);
    assert_eq!(payload, b"beforeafter");
    assert_eq!(reads, ["c"]);
}

#[test]
fn escape_aborted_osc_is_passed_through_and_following_read_is_collected() {
    let input = b"\x1b]52;c\x1b]52;c;?\x07After";
    let (payload, reads) = filter_chunks(&[input]);
    assert_eq!(reads, ["c"]);
    assert_eq!(payload, b"\x1b]52;cAfter");
}

proptest! {
    /// 可打印 ASCII 文本（必无 ESC）必须原样透传，且不产生读取/清屏/代答事件。
    ///
    /// 这是输入过滤器最根本的不变量：`filter_input` 的快速路径对不含 ESC 的输入
    /// 直接借用返回，逐字节扫描路径也只作用于 ESC 引入的序列。本属性钉住该契约——
    /// 此后任何改动（移除快速路径、让某类改写波及普通文本）都会先在这里判红，
    /// 而普通输出被过滤器改写是终端最不可接受的静默损坏。
    ///
    /// 扫描路径的跨块行为由上方按块手写的用例钉住（split_across_chunks 等）；
    /// 这里只负责「普通文本绝不误伤」这条最高优先级的恒等式。
    #[test]
    fn printable_text_passthrough_identity(bytes in proptest::collection::vec(0x20u8..=0x7eu8, 0..512)) {
        let filtered = filter_input(
            bytes.as_slice(),
            MediaCapabilities {
                shared_memory: false,
                temp_dir: None,
            },
        );
        prop_assert_eq!(filtered.payload.as_ref(), bytes.as_slice());
        prop_assert!(filtered.clipboard_reads.is_empty());
        prop_assert!(filtered.clears.is_empty());
        prop_assert!(filtered.responses.is_empty());
        prop_assert!(filtered.carry.is_empty());
    }
}

fn filter_stateful_chunks(chunks: &[&[u8]]) -> (Vec<u8>, Vec<String>, Vec<Clear>) {
    let mut state = FilterState::default();
    let mut payload = Vec::new();
    let mut reads = Vec::new();
    let mut clears = Vec::new();
    let mut carry: Vec<u8> = Vec::new();
    for chunk in chunks {
        let joined = [carry.as_slice(), chunk].concat();
        let filtered = filter_input_stateful(
            &joined,
            MediaCapabilities {
                shared_memory: false,
                temp_dir: None,
            },
            &mut state,
        );
        payload.extend_from_slice(&filtered.payload);
        reads.extend(filtered.clipboard_reads);
        clears.extend(filtered.clears);
        carry = filtered.carry.into_owned();
    }
    (payload, reads, clears)
}

#[test]
fn long_string_split_st_keeps_inner_sequences_inert() {
    // 长 APC 跨块：ESC 与 C1 引入符在 APC 中会中止字符串（与 libghostty 一致），
    // 故“内部伪序列”只使用 APC 数据字节；ST 切分后真清屏仍被判定。
    let (payload, reads, clears) = filter_stateful_chunks(&[
        b"\x1b_Gi=1;AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAABC",
        b"more\x1b",
        b"\\\x1b[2J",
    ]);
    assert!(reads.is_empty(), "APC 内未出现 OSC52 读取: {reads:?}");
    assert_eq!(clears.len(), 1, "只有 ST 后的真清屏被标记: {clears:?}");
    assert_eq!(clears[0].kind, ClearKind::Display);
    assert!(payload.ends_with(b"\x1b[2J"));
}

#[test]
fn osc_c1_is_data_not_terminator() {
    // libghostty: OSC 中 0x9C 是 osc_put 数据（UTF-8 兼容），不是 ST。
    let (payload, reads, clears) = filter_stateful_chunks(&[b"\x1b]0;title\x9chello\x07\x1b[2J"]);
    assert!(reads.is_empty());
    assert_eq!(clears.len(), 1, "OSC 内 0x9C 是数据，只有 BEL 后的清屏被标记");
    assert_eq!(payload, b"\x1b]0;title\x9chello\x07\x1b[2J");
}

#[test]
fn apc_c1_st_terminates_and_c1_introducers_abort() {
    // 0x9C 结束 APC 后真清屏；APC 内 0x9D 中止并开启 OSC52 读取。
    let (_, reads, clears) = filter_stateful_chunks(&[b"\x1b_Gi=1;AAAA\x9c\x1b[3J"]);
    assert_eq!(clears.len(), 1);
    assert!(reads.is_empty());
    let (_, reads, _) = filter_stateful_chunks(&[b"\x1b_hello\x9d52;c;?\x07"]);
    assert_eq!(reads, ["c"], "APC 内 C1 OSC 引入符须拦截读取");
    let (_, _, clears) = filter_stateful_chunks(&[b"\x1b_hello\x9b3J"]);
    assert_eq!(clears.len(), 1, "APC 内 C1 CSI 清屏须标记");
}

#[test]
fn ground_raw_c1_is_not_introducer() {
    let (payload, reads, clears) = filter_stateful_chunks(&[b"\x9d52;c;?\x07\x9b3J"]);
    assert!(reads.is_empty(), "ground 裸 C1 不是引入符");
    assert!(clears.is_empty());
    assert_eq!(payload, b"\x9d52;c;?\x07\x9b3J");
}

#[test]
fn dcs_passthrough_high_bytes_are_data() {
    // libghostty: DCS passthrough 中 0x80-0xFF（含 0x9C/0x9D）是 put 数据。
    let (_, reads, clears) =
        filter_stateful_chunks(&[b"\x1bP1$r\x9d52;c;?\x9c\x90\x1b\\\x1b[2J"]);
    assert!(reads.is_empty(), "DCS 载荷内高字节是数据");
    assert_eq!(clears.len(), 1, "只有 ST 后真清屏");
}

/// 惰性 Cow：无序列被丢弃时载荷整块借用输入（SGR/清屏标记都不物化），
/// 有序列被丢弃时才物化拼接，内容与逐字节拷贝路径一致。
#[test]
fn payload_borrows_input_until_a_sequence_is_dropped() {
    let capabilities = MediaCapabilities {
        shared_memory: false,
        temp_dir: None,
    };
    let passthrough = filter_input(b"\x1b[31mred text\x1b[0m\x1b[2Jtail", capabilities);
    assert!(
        matches!(passthrough.payload, Cow::Borrowed(_)),
        "全透传块不得拷贝载荷"
    );
    assert_eq!(passthrough.clears.len(), 1, "清屏标记在借用路径同样产出");

    let dropped = filter_input(b"before\x1b[*xafter", capabilities);
    assert!(
        matches!(dropped.payload, Cow::Owned(_)),
        "DECSACE 被丢弃后载荷必须物化拼接"
    );
    assert_eq!(dropped.payload.as_ref(), b"beforeafter");

    // 块尾不完整 CSI 被扣留：载荷是借用的输入前缀，carry 是借用的后缀。
    let carried = filter_input(b"text\x1b[2", capabilities);
    assert!(matches!(carried.payload, Cow::Borrowed(_)));
    assert_eq!(carried.payload.as_ref(), b"text");
    assert_eq!(carried.carry.as_ref(), b"\x1b[2");
}

/// mode 2033 单参数形式被接管：不透传上游，应答由本层给出；
/// 多参数形式透传（上游恒可见应答至多多一份，不误报不可见）。
#[test]
fn visibility_mode_forms_are_intercepted() {
    let (payload, responses) = filter(b"a\x1b[?2033hb");
    assert_eq!(payload, b"ab", "DECSET 2033 不得透传上游");
    assert_eq!(responses, vec![b"\x1b[?999;1n".to_vec()]);

    let (payload, responses) = filter(b"\x1b[?2033$p");
    assert!(payload.is_empty());
    assert_eq!(responses, vec![b"\x1b[?2033;2$y".to_vec()]);

    let (payload, responses) = filter(b"\x1b[?998n");
    assert!(payload.is_empty());
    assert_eq!(responses, vec![b"\x1b[?999;1n".to_vec()]);

    let (payload, responses) = filter(b"\x1b[?2033;1004h");
    assert_eq!(payload, b"\x1b[?2033;1004h", "多参数形式透传上游");
    assert!(responses.is_empty());
}

/// 可见性变化报告只在启用且值变化时产生；RIS 停用报告。
#[test]
fn visibility_change_report_requires_enable_and_change() {
    let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let mut state = FilterState::default();
    state.set_visible_flag(std::sync::Arc::clone(&flag));
    assert!(
        state.take_visibility_change_report().is_none(),
        "未启用不报"
    );

    let capabilities = MediaCapabilities {
        shared_memory: false,
        temp_dir: None,
    };
    let _ = filter_input_stateful(b"\x1b[?2033h", capabilities, &mut state);
    assert!(
        state.take_visibility_change_report().is_none(),
        "启用时已报告当前值，无变化不重复报"
    );
    flag.store(false, std::sync::atomic::Ordering::Release);
    assert_eq!(
        state.take_visibility_change_report(),
        Some(b"\x1b[?999;2n".to_vec())
    );
    let _ = filter_input_stateful(b"\x1bc", capabilities, &mut state);
    flag.store(true, std::sync::atomic::Ordering::Release);
    assert!(
        state.take_visibility_change_report().is_none(),
        "RIS 后报告停用"
    );
}
