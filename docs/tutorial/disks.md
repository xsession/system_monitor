# 7. Clean up a disk

A drive is nearly full. You will find out what takes the space, what makes it grow, and whether the drive is still sound.

<video controls muted playsinline preload="none" poster="../../assets/tutorial/disks.jpg" src="../../assets/tutorial/disks.mp4" aria-label="Scanning a folder, going into it on the map, and finding what grew"></video>

*Without sound. The drives and folders are examples.*

## See what takes the space

1. Open **Disks**.
2. Enter your home folder next to **Scan folder** and press the button. A home folder usually takes less than a minute.
3. Look at the **Map**. Each box is a folder or file, as large as its share.

[![The map of a home folder, with the list of its folders below](../assets/tutorial/disks.png)](../assets/tutorial/disks.png)

Click a folder to go into it, and use the path above the map to go back. The list below the map has the same in figures, and under it the **Biggest files**, wherever they are.

The colours stand for the kind of file. A large box of *archives* in Downloads is usually easy to part with.

## See what makes it grow

What is large is not always the problem. It may have been there for years. More telling is what *grows*:

1. Tick **daily** next to your home folder. From now on it is measured once a day.
2. Come back in a week and open the folder again.

[![The size over eight weeks, and the places that grew most](../assets/tutorial/disk-growth.png)](../assets/tutorial/disk-growth.png)

*Eight weeks of example data.*

The list names the places where the growth happened, the worst first. Here the checkpoints of a project are to blame: a file is added every week and none is ever deleted. Choose another date under **since** to compare with an earlier time.

To see the growth on the map, press **Growth** above it. The stronger the orange, the more of the folder is new:

[![The map coloured by growth. The checkpoints stand out](../assets/tutorial/disk-map-growth.png)](../assets/tutorial/disk-map-growth.png)

## Make room

Right-click a file or folder and choose **Move to the trash**. You are shown what it is and asked first. The room gets free when you empty the trash; **Delete for good** frees it at once. [All entries of the menu](../disks.md#delete-and-open-files)

| Often large | What to do |
| --- | --- |
| Downloads | Delete what is installed or can be downloaded again |
| Caches of browsers and programs | Clear them in the program itself |
| Old project results, disk images, video sources | Move them to another drive |
| Folders of the system | Leave them alone. Use the cleaning tool of your system |

Scan again afterwards to see what it brought.

## Check the drive

A full drive can be cleaned up. A failing one must be replaced. Under **Bad sectors**, choose the drive and press **Quick check**:

<video controls muted playsinline preload="none" poster="../../assets/tutorial/bad-sectors.jpg" src="../../assets/tutorial/bad-sectors.mp4" aria-label="The check fills a map of the drive. Most is green, some fields are red, and a table says where"></video>

*Example data, sped up. This one is a check of the whole drive.*

- All **green**: every sample could be read. **Check whole drive** makes sure, but takes hours. Let it run overnight.
- **Red**: this place cannot be read. Back up now, and replace the drive.

The system asks for your password, because this reads past the rights of files. The check never writes.

!!! info "What happens inside"
    How folders are added up, why the growth list counts nothing twice, and how the check closes in on a bad sector: [Disks](../theory/disks.md).

More: [Disks](../disks.md) in the guide. Next: [get told](alerts.md).
