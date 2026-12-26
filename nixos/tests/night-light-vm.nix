{ pkgs }:
''
  def enable_night_light_trace(machine, fake_backlight=False, constant_warmth=None):
      config = "/etc/wros/sway-writing.conf"
      script = machine.succeed(
          f"sed -nE 's|^exec \"[^\"]* ([^\" ]+/libexec/wros-night-light)\"$|\\1|p' {config}"
      ).strip()
      assert script.startswith("/nix/store/"), script
      if constant_warmth:
          saved = {
              "version": 1,
              "night": {"enabled": True, "day_kelvin": constant_warmth, "night_kelvin": constant_warmth, "strength": 100},
              "automatic": False,
              "webcam": False,
          }
          command = "mkdir -p ~/.config/wros && printf %s " + shlex.quote(json.dumps(saved))
          command += " > ~/.config/wros/night-light.json"
          machine.succeed(f"su -s /bin/sh writer -c {shlex.quote(command)}")
      if fake_backlight:
          # A virtio display has no laptop backlight. Give the display helper a
          # writable brightness file and the VM's output name.
          machine.succeed(
              "install -d -o writer /run/test-backlight/vm"
              " && echo 50 >/run/test-backlight/vm/brightness"
              " && echo 100 >/run/test-backlight/vm/max_brightness"
              " && ln -s brightness /run/test-backlight/vm/actual_brightness"
              " && chown writer /run/test-backlight/vm/brightness"
          )
          local = "/run/wros-test-night-light"
          machine.succeed(
              "sed -e 's@/sys/class/backlight@/run/test-backlight@' "
              "-e 's@^    *internal = next(.*@        internal = next(iter(display.outputs), (None, False))[0]@' "
              f"{script} >{local} && chmod 755 {local}"
          )
      else:
          local = script
      # The session sends the helper's output to the journal; the trace goes to a file.
      traced = "/run/wros-test-night-light-traced"
      machine.succeed(
          f"printf '#!/bin/sh\nexec {local} 2>>/run/user/1000/test-night-light.log\n' >{traced} && chmod 755 {traced}"
      )
      machine.succeed(
          f"sed -e '1i swaybg_command ${pkgs.swaybg}/bin/swaybg' "
          f"-e '\\|/libexec/wros-night-light\"$|{{s|^exec \"|exec \"WAYLAND_DEBUG=1 |;"
          f"s|{script}\"$|{traced}\"|;}}' "
          f"{config} >/run/wros-test-writing.conf && mount --bind /run/wros-test-writing.conf {config}"
      )

  def night_light(machine, *request):
      code = (
          "import glob, json, socket\n"
          "path, = glob.glob('/run/user/1000/wros-night-light-*.sock')\n"
          "with socket.socket(socket.AF_UNIX) as sock:\n"
          "    sock.settimeout(5)\n"
          "    sock.connect(path)\n"
          "    sock.sendall(" + repr((json.dumps(request) + "\n").encode()) + ")\n"
          "    print(sock.makefile().readline())\n"
      )
      command = "${pkgs.python3}/bin/python3 -c " + shlex.quote(code)
      reply = json.loads(machine.succeed(f"su -s /bin/sh writer -c {shlex.quote(command)}"))
      assert "error" not in reply, reply
      return reply

  def assert_single_gamma_control(trace):
      # Allow at most one active gamma control per wl_output at a time.
      active_by_output = {}
      output_by_control = {}
      for line in trace.splitlines():
          if "[discarded]" in line:
              continue
          if "get_gamma_control" in line:
              # The Rust backend uses @; libwayland uses # and prefixes new IDs.
              created = re.search(
                  r"get_gamma_control\((?:new id )?(?:zwlr_gamma_control_v1|\[unknown\])[@#](\d+),\s*"
                  r"(?:wl_output|\[unknown\])[@#](\d+)\)",
                  line,
              )
              assert created, f"cannot read gamma object or output ID: {line}"
              control_id, output_id = created[1], created[2]
              assert output_id not in active_by_output, (
                  f"overlapping gamma controls on wl_output {output_id} "
                  f"(active {active_by_output[output_id]}, new {control_id}):\n{trace}"
              )
              active_by_output[output_id] = control_id
              output_by_control[control_id] = output_id
          else:
              released = re.search(r"zwlr_gamma_control_v1[@#](\d+)\.(?:destroy|failed)\b", line)
              if released:
                  control_id = released[1]
                  output_id = output_by_control.pop(control_id, None)
                  if output_id is not None and active_by_output.get(output_id) == control_id:
                      del active_by_output[output_id]

  def gamma_owner(machine):
      log = "/run/user/1000/test-night-light.log"
      # The trace is append-only, and sunsetr can write a line in several calls.
      complete = f'head -n "$(wc -l < {log})" {log}'
      request = "zwlr_gamma_control_manager_v1.*get_gamma_control"
      machine.wait_until_succeeds(f"{complete} | grep -E '{request}' >/dev/null", timeout=15)
      pids = machine.succeed("pgrep -x sunsetr || true").splitlines()
      assert len(pids) <= 1, f"multiple sunsetr clients: {pids}"
      if pids:
          machine.succeed(f"test \"$(ps -o user= -p {pids[0]} | xargs)\" = writer")
          rss = machine.succeed(f"ps -p {pids[0]} -o rss=").strip()
          print(f"sunsetr PID {pids[0]}, RSS on the guest: {rss} KiB")
      else:
          machine.succeed(f"{complete} | grep -E 'zwlr_gamma_control_v1.*failed' >/dev/null")
          print("QEMU rejected the gamma table. The Wayland gamma handshake is visible.")
      machine.fail("pgrep -u writer -f -- '^[^ ]*/grimoire --wros-colour-worker'")
      trace = machine.succeed(
          f"{complete} | grep -E '{request}|zwlr_gamma_control_v1.*(destroy|failed)'"
      )
      assert_single_gamma_control(trace)
      return pids
''
