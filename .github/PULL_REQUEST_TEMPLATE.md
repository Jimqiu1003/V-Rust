## 变更与使用场景

<!-- 关联 Issue，说明问题如何触发、修改后操作员会看到什么。 -->

## 验证

- [ ] `cargo fmt --all --check` 和 `./scripts/check-docs.ps1`
- [ ] `cargo clippy --locked --workspace --release --all-targets -- -D warnings`
- [ ] `cargo test --locked --workspace --release --all-targets` 和工作区文档测试
- [ ] 按 [TESTING.md](../docs/TESTING.md) 记录相关素材、设备和对照结果
- [ ] 已说明未覆盖的现场场景及回退办法

## 交付检查

- [ ] 已检查旧工程、双语界面和输出安全相关影响
- [ ] 没有私人素材、个人路径、凭据或未授权截图
- [ ] 已更新相关说明与 CHANGELOG
- [ ] 新贡献按 MIT OR Apache-2.0 提供
