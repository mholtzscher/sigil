# Changelog

## [0.6.0](https://github.com/mholtzscher/sigil/compare/v0.5.0...v0.6.0) (2026-12-29)


### Features

* **calendar:** pick a call link from one invite row ([#52](https://github.com/mholtzscher/sigil/issues/52)) ([f8c6470](https://github.com/mholtzscher/sigil/commit/f8c647067e5ed3acc1ae704d84cabfa1578a7991))
* **calendar:** refresh meetings while the launcher is hidden ([#55](https://github.com/mholtzscher/sigil/issues/55)) ([b69b09d](https://github.com/mholtzscher/sigil/commit/b69b09d9cfb08557a04f3848ef0eb9e11487bf2f))
* **calendar:** show configurable meeting reminders while the launcher is hidden ([#56](https://github.com/mholtzscher/sigil/issues/56)) ([98a2100](https://github.com/mholtzscher/sigil/commit/98a2100e090a79ba972591f4a79acb24b0756727))
* **launcher:** highlight important and time-sensitive results ([#54](https://github.com/mholtzscher/sigil/issues/54)) ([bff615f](https://github.com/mholtzscher/sigil/commit/bff615ff3ed30fe5524a4a5c5963cb770efda33d))
* **shell:** add eight screen effects to the launcher ([#57](https://github.com/mholtzscher/sigil/issues/57)) ([0278db2](https://github.com/mholtzscher/sigil/commit/0278db28f580f58f524d8d7ae089571826b046b0))

## [0.5.0](https://github.com/mholtzscher/sigil/compare/v0.4.0...v0.5.0) (2026-12-28)


### Features

* **clipboard:** enlarge image previews and show filenames ([#51](https://github.com/mholtzscher/sigil/issues/51)) ([7eae1c3](https://github.com/mholtzscher/sigil/commit/7eae1c3084870a0fd5b7454985f9ae7bcf2de972))


### Bug Fixes

* **apps:** index Finder and CoreServices utilities on macOS ([#49](https://github.com/mholtzscher/sigil/issues/49)) ([7cc4ac2](https://github.com/mholtzscher/sigil/commit/7cc4ac25fce0b412082ec7d5590ecb076ba7272c))

## [0.4.0](https://github.com/mholtzscher/sigil/compare/v0.3.0...v0.4.0) (2026-12-22)


### Features

* **calendar:** show current and upcoming calls in the launcher ([#46](https://github.com/mholtzscher/sigil/issues/46)) ([c7a1a51](https://github.com/mholtzscher/sigil/commit/c7a1a51d9d27a1c1a7a20d841edf2a71b38ce127))
* **clipboard:** keep the history preview stable in streamer mode ([#40](https://github.com/mholtzscher/sigil/issues/40)) ([0815381](https://github.com/mholtzscher/sigil/commit/08153817042203fc7d1a572f22828bc1529b924c))
* **emoji:** fit 12 emoji per row in the picker ([#42](https://github.com/mholtzscher/sigil/issues/42)) ([01e7bf4](https://github.com/mholtzscher/sigil/commit/01e7bf46105aeb0290e3eef96902af50159a4260))
* **scripts:** expand leading tilde in extra script directories ([#47](https://github.com/mholtzscher/sigil/issues/47)) ([d34f753](https://github.com/mholtzscher/sigil/commit/d34f753c31e5d9e7de1fe0cf750fe39b65e1b62a))
* **streamer:** hold Option or Alt to reveal the selected preview ([#41](https://github.com/mholtzscher/sigil/issues/41)) ([18f05c2](https://github.com/mholtzscher/sigil/commit/18f05c2567434e8b41deee90379ecd760515584e))


### Bug Fixes

* **apps:** discover macOS apps in nested folders ([#43](https://github.com/mholtzscher/sigil/issues/43)) ([315735c](https://github.com/mholtzscher/sigil/commit/315735ca3bf55320d166263e0283e1c77aaa88dd))
* **processes:** credit listening ports to every socket holder on Linux ([#32](https://github.com/mholtzscher/sigil/issues/32)) ([89f71a2](https://github.com/mholtzscher/sigil/commit/89f71a2580ddf0fb165c59c721e7cf561cd25e27))
* **settings:** leave space below macOS window controls ([#37](https://github.com/mholtzscher/sigil/issues/37)) ([0e7c9a3](https://github.com/mholtzscher/sigil/commit/0e7c9a39c3212284b4ed81b560286e0699a605b1))
* **shell:** keep result icons from flashing across section headers ([#36](https://github.com/mholtzscher/sigil/issues/36)) ([e67a000](https://github.com/mholtzscher/sigil/commit/e67a000c8b4ceb46478a2b697691783a1fa75902))


### Performance Improvements

* **clipboard:** improve clipboard history opening and scrolling performance ([#45](https://github.com/mholtzscher/sigil/issues/45)) ([9c2a420](https://github.com/mholtzscher/sigil/commit/9c2a42044d52222583bd97170ba4c9f6338ac728))
* **clipboard:** preload nearby previews and show thumbnails first ([#35](https://github.com/mholtzscher/sigil/issues/35)) ([f21a3cc](https://github.com/mholtzscher/sigil/commit/f21a3cc6fbee984a73260f1d86eb720ad56ede86))
* eliminate high-severity UI blocking, worker starvation, and memory bounds ([#34](https://github.com/mholtzscher/sigil/issues/34)) ([3e0ec2d](https://github.com/mholtzscher/sigil/commit/3e0ec2dcf552cd2f66d25a71e0bdddffceea2f71))

## [0.3.0](https://github.com/mholtzscher/sigil/compare/v0.2.0...v0.3.0) (2026-12-20)


### Features

* **aws:** add AWS Environments plugin for IAM Identity Center start pages ([#31](https://github.com/mholtzscher/sigil/issues/31)) ([41357b4](https://github.com/mholtzscher/sigil/commit/41357b45df24cf999ca05e3b9b3bad5413dcf5b1))
* **core:** let plugins register command keywords ([#17](https://github.com/mholtzscher/sigil/issues/17)) ([2e007b0](https://github.com/mholtzscher/sigil/commit/2e007b0185f13178db47191cf1fa02b36b393a51))
* **devtools:** add searchable developer tools and per-tool settings ([#19](https://github.com/mholtzscher/sigil/issues/19)) ([65b0b71](https://github.com/mholtzscher/sigil/commit/65b0b711b9957659bc66a753f9d722fc4da5a733))
* **devtools:** merge JSON and Base64 tools, load the clipboard on open, accept multiline input ([#23](https://github.com/mholtzscher/sigil/issues/23)) ([5a396b2](https://github.com/mholtzscher/sigil/commit/5a396b2a8be69c5f6c7e0837f5a347e4e12351f9))
* **devtools:** show result values in rows and group JWT output ([#22](https://github.com/mholtzscher/sigil/issues/22)) ([c3f9c79](https://github.com/mholtzscher/sigil/commit/c3f9c79a38faace05a8867b7891f4b9ee21e0798))
* **github:** search repositories and pull requests ([#12](https://github.com/mholtzscher/sigil/issues/12)) ([16b7ae8](https://github.com/mholtzscher/sigil/commit/16b7ae8b3a762a3ba3ae65bc71c3f4d47559b052))
* **launcher:** pin Restart to Update first when an update is staged ([#16](https://github.com/mholtzscher/sigil/issues/16)) ([09c0efb](https://github.com/mholtzscher/sigil/commit/09c0efbdb281d3381ec97d1894e2fee464388a8c))
* **quicklinks:** manage links in a list, add icons and delete confirmation ([#14](https://github.com/mholtzscher/sigil/issues/14)) ([ea60a25](https://github.com/mholtzscher/sigil/commit/ea60a25973574cd0d9aa8b9766e53d2a6350525f))
* **scripts:** enter script arguments inline in the search bar ([#28](https://github.com/mholtzscher/sigil/issues/28)) ([13f7a36](https://github.com/mholtzscher/sigil/commit/13f7a36b83ddba0178e430229c0e939f1782f8e9))
* **search:** show commands when the query is empty ([#10](https://github.com/mholtzscher/sigil/issues/10)) ([2baba9c](https://github.com/mholtzscher/sigil/commit/2baba9cd1f943188c57c07ba44d4b6cea7027ab2))
* **settings:** show the installed version on the Updates page ([#13](https://github.com/mholtzscher/sigil/issues/13)) ([770256d](https://github.com/mholtzscher/sigil/commit/770256d81954502ece4017d8bbcb121a0fa64427))
* **shell:** replace expanding multiline command bar with chip and editor ([#30](https://github.com/mholtzscher/sigil/issues/30)) ([192dc9e](https://github.com/mholtzscher/sigil/commit/192dc9ecedc169bbd11ef71f4dd837f62eb8ac23))


### Bug Fixes

* **shell:** match the UI palette to the app icon ([#18](https://github.com/mholtzscher/sigil/issues/18)) ([454766d](https://github.com/mholtzscher/sigil/commit/454766d440b73faa7c25dbabc022b1976689ca6c))
* **shell:** stop command titles flashing amber during navigation ([#26](https://github.com/mholtzscher/sigil/issues/26)) ([a8300ae](https://github.com/mholtzscher/sigil/commit/a8300ae1d80912331f413caec3b768aa77fc6c0a))

## [0.2.0](https://github.com/mholtzscher/sigil/compare/v0.1.0...v0.2.0) (2026-12-19)


### Features

* **processes:** add Kill Process plugin ([#3](https://github.com/mholtzscher/sigil/issues/3)) ([9182f4e](https://github.com/mholtzscher/sigil/commit/9182f4e178bdb0ddd2aaf46e8632d90f929915c9))
* **settings:** add an Enabled switch to each plugin ([#5](https://github.com/mholtzscher/sigil/issues/5)) ([941c239](https://github.com/mholtzscher/sigil/commit/941c23958089246a98008d10008c018f8bd46f69))
* **settings:** choose the release channel in Settings ([#6](https://github.com/mholtzscher/sigil/issues/6)) ([84c40d7](https://github.com/mholtzscher/sigil/commit/84c40d70dc8db5f48dbe3ea1f971346145a6b5a5))


### Bug Fixes

* **settings:** keep secret editor buttons visible with long keys ([#2](https://github.com/mholtzscher/sigil/issues/2)) ([8dd8a2a](https://github.com/mholtzscher/sigil/commit/8dd8a2a7647d6f5b3ee1db5d64cb41460ee7669b))

## 0.1.0 (2026-12-19)

First release for Apple Silicon Macs and x86_64 Linux. Search for apps and commands, enable Launch at Login, and install signed updates from Sigil.
