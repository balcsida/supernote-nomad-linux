# sncloud next to Supernote's own sync

What Ratta's software does is taken from its public support pages and changelogs (listed at the
end; the user manual PDFs could not be read), in our own words. What the cloud's interface allows
is taken from the open-source clients named in `src/cloud.rs`. "Done" means done and tested
against the stand-in in `tests/cloud.rs`. Download, upload, rename, move, delete and conflicts were also tried
against the real cloud in a throwaway folder.

## Sync of files

| Feature | What Supernote does | State here |
|---|---|---|
| Which folders | In Settings > Drive the user ticks the folders to sync (ticking was removed in 3.14.27 and came back in 3.15.27). The tablet's top folders are Note, Document, EXPORT, SCREENSHOT, INBOX, MyStyle. | Done: `sync DIR [FOLDER...]`, all six without a FOLDER. Only whole top folders can be chosen, not single subfolders. |
| Sync by hand | A tap on the sync icon in the top bar; needs Wi-Fi. | Done: `sncloud sync DIR`. |
| Sync by itself | A switch in Settings > Drive, for Supernote Cloud only; the one trigger the pages name is leaving a note with "Back to Files". | Partly: `sync --every MINUTES`, or one `sync` from a timer. Not started by closing a note: that is for the notes app to do, by running `sncloud sync`. |
| Both directions | Not said in so many words; the pages describe keeping two devices the same. | Done: new and changed files go both ways. |
| Folders | Synced with the files. | Done: made, and removed when deleted on one side and empty on the other. The top folders are never removed. |
| A file changed on two devices | Advice is to avoid it. Since 3.30.45 / 3.31.45 (Oct 2026) the tablet finds such files and helps to resolve them; the pages do not say how the copies are named or which one wins. | Done, in our own way: nobody wins. The cloud's version keeps the name, this device's is kept beside it as `name (conflict from this device DATE TIME).ext` (UTC), and both end up on both sides. A run that only downloads leaves such a file as it is here and calls it waiting. |
| Deletions | Since the same versions, a file deleted on the tablet has its cloud copy moved to the cloud's recycle bin (the bin can be switched off on the account's web page). Whether a deletion in the cloud removes the file on the tablet is not said. | Done both ways, but only for a file that the state file shows as synced and unchanged since. Deleted here: the cloud's delete call (its recycle bin, says sncloud-go). Deleted in the cloud: the file here moves to `DIR/.sncloud/trash`. More than 10 files and more than half of all at once need `--allow-deletes`. |
| The cloud's recycle bin | Listed, restored and emptied on the web page. | Not done: use the web page. (The calls are known from sncloud-go.) |
| Rename and move | The Partner apps rename and move in the cloud. | Done: a file that went away and came up under another name with the same content is renamed or moved on the other side, without sending its content again. A renamed folder is done file by file. |
| A changed file | Not described. | Done, with a detour: the cloud's old version is deleted (recycle bin) and the new one sent, because no client says what the cloud does with a second file of a name. |
| Rules for names | Partner 2.6 fixed conflicts that came from differing rules for file names and from renames that only change upper and lower case. | Unknown. Names go as they are; what the cloud refuses is reported for that file and the rest goes on. Names beginning with a dot are not synced in either direction. |
| Big notebooks | Ratta names large single-file notes as a cause of sync conflicts (blog, Oct 2025). | Done in one request per file whatever its size, as the Python clients do. The tablet's own software sends parts of 8 MiB (sncloud-go); not done. |
| Interrupted sync | 3.22.31 fixed Wi-Fi dropping when the tablet slept during a sync. | Done: files arrive under a temporary name and are checked against the cloud's checksum before they take their place; a run that is cut off is finished by the next one. Nothing keeps the tablet awake during a run. |
| Progress and state | The icon in the top bar. | Done: `sncloud status` and the status file; one line per file on the output of `sync`. No progress within a file. |
| Dry run | None. | Done: `sync --dry-run`. |
| Used and free space | 32 GB free of charge (marketing page). | Not shown. (The call is known from sncloud-go.) |
| Two devices at once | The tablet takes a lock in the cloud for the time of its sync (sncloud-go's description of the tablet's interface). | Not done: the browser's interface, which this program uses, has no lock. Two runs of this program on one folder exclude each other. |
| Only what changed | 3.23.32 improved efficiency; the cloud announces changes on a web socket (sncloud-go). | Not done: every run asks for the list of every folder, and reads no file here whose size and time are as they were. |

## Account

| Feature | What Supernote does | State here |
|---|---|---|
| Login with e-mail and password | The same account on tablet, web and Partner apps. | Done; the password is never stored, only the key the cloud hands out. |
| Code by e-mail at login | Not described by Ratta; the clients met it from late 2025 on when logging in from a new place. | Done as supernote-cloud does it; a code that is wrong or too old is asked for again, three times. |
| Login with a phone number, code by SMS | Sign-up and the mobile app's quick login take a phone number. | Not done: the reference documents the e-mail way only, and there is no phone account to try. |
| Sign up, change or reset the password | On the tablet or the web page. | Not done: use the web page. |
| Server by region | Servers in several regions; the nearest is recommended. Where the choice is made is not said. | Not done: `https://cloud.supernote.com/api` only. `SNCLOUD_API` names another address. The China region is not supported by any client read. |
| One tablet, one account | A tablet is bound to its account; changing it needs a factory reset. | Not done, on purpose: this program logs in like a browser and binds nothing. `logout` and `login` change the account; then use an empty folder. |
| Log out | In the settings. | Done: `sncloud logout` (tells the cloud, forgets the key). |

## Other clouds and other things that sync

| Feature | What Supernote does | State here |
|---|---|---|
| Dropbox, Google Drive, OneDrive | Chosen in Settings > Drive in place of Supernote Cloud; synced by hand only. | Not done: each needs an app registered with the provider, which the owner has not made. `plan` in `src/sync.rs` knows nothing of Supernote; a provider would bring list, download, upload, mkdir, delete, rename and move. |
| Private cloud (beta) | A server to host oneself, with the same sync. | Not tried. `SNCLOUD_API` can point at one, but sncloud-go says it takes uploads in another form than the one sent here. |
| WebDAV (NetVirtualDisk) | An app that browses a WebDAV server such as Nextcloud. | Not done. |
| To-do lists | Synced with the Partner apps (a switch under My Account > Data Sync). | Not done; the calls are described in supernote-cloud's issue 2 and in sncloud-go. |
| Digests | Synced with the Partner apps since 3.24.38. | Not done. |
| Calendar | Google or Outlook calendars. | Not done. |
| Notes as PDF or PNG | The cloud converts a note on request (Partner apps, web page). | Not done; the calls are in supernote-cloud. |
| Partner apps, Supernote Linking, Browse & Access, share by QR code, e-mail, Kindle, InkHub | Other ways to move or read files. | Not sync with the cloud: not done. |

## Sources for the middle column

- support.supernote.com: `changelog-for-manta-and-nomad`, `en_US/changelog-for-the-beta-versions-of-manta-and-nomad`,
  `transfer-files`, `supernote-cloud-auto-sync`, `faq/when-do-my-notes-get-automatically-synced-to-supernote-cloud-`,
  `create-your-supernote-account`, `supernote-cloud`, `setting-up-your-own-supernote-private-cloud-beta`,
  `supernote-private-cloud-changelog`, `en_US/Tools-Features/1753209-supernote-partner-app-for-mobile`
- ratta.helpjuice.com/how-to-sync-files-between-two-devices
- supernote.com/blogs/supernote-blog/talking-about-supernote-s-next-major-software-focus
- The 32 GB and the list of regions come from a marketing page that only a search engine still showed.
