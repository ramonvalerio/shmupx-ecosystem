-- Prints the game settings (soft DIPs) of a running Neo Geo game: names from the cartridge header, values
-- from the BIOS work RAM at 0x10FD84. Read only; used to check the level stored in a ranked start state.
--
--   shmupx-engine <rom> -rompath <roms> -skip_gameinfo -video none -sound none -nothrottle \
--     -nvram_directory <empty> -cfg_directory <empty> -state_directory <copy of states> -state shmupx_ranked \
--     -autoboot_delay 0 -autoboot_script neogeo_softdip.lua
if SHMUPX_SOFTDIP_SUB then return end
local frame = 0
SHMUPX_SOFTDIP_SUB = emu.add_machine_frame_notifier(function()
	frame = frame + 1
	if frame ~= 90 then return end
	local mem = manager.machine.devices[":maincpu"].spaces["program"]
	local header = mem:read_u32(0x116 + 4 * mem:read_u8(0x10fd83)) -- one table per region
	local cursor = header + 32
	local function next_label()
		local chars = {}
		for i = 0, 11 do
			local c = mem:read_u8(cursor + i)
			chars[#chars + 1] = (c >= 32 and c < 127) and string.char(c) or '.'
		end
		cursor = cursor + 12
		return (table.concat(chars):gsub('%s+$', ''))
	end
	for i = 0, 1 do -- time settings
		if mem:read_u16(header + 16 + 2 * i) ~= 0xffff then
			print(string.format('SOFTDIP %06x %s = 0x%04x', 0x10fd84 + 2 * i, next_label(), mem:read_u16(0x10fd84 + 2 * i)))
		end
	end
	for i = 0, 1 do -- counters
		if mem:read_u8(header + 20 + i) ~= 0 then
			print(string.format('SOFTDIP %06x %s = %d', 0x10fd88 + i, next_label(), mem:read_u8(0x10fd88 + i)))
		end
	end
	for i = 0, 9 do -- options: high nibble is the default, low nibble the number of choices
		local count = mem:read_u8(header + 22 + i) & 0x0f
		if count > 0 then
			local name, choices = next_label(), {}
			for _ = 1, count do choices[#choices + 1] = next_label() end
			local value = mem:read_u8(0x10fd8a + i)
			print(string.format('SOFTDIP %06x %s = %s (value %d of %s)', 0x10fd8a + i, name, tostring(choices[value + 1]),
				value, table.concat(choices, ', ')))
		end
	end
	manager.machine:exit()
end)
