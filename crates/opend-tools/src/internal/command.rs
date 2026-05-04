use super::*;

pub(super) fn command_display(arguments: &Value) -> String {
    if let Some(command) = arguments.get("command") {
        if let Some(text) = command.as_str() {
            return text.to_owned();
        }
        if let Some(items) = command.as_array() {
            return items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" ");
        }
    }
    String::new()
}

pub(super) fn build_command(arguments: &Value, shell: bool) -> Result<Command, String> {
    let command_value = arguments
        .get("command")
        .ok_or_else(|| "missing required argument: command".to_owned())?;

    if shell {
        let command_text = if let Some(text) = command_value.as_str() {
            text.to_owned()
        } else if let Some(items) = command_value.as_array() {
            items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            return Err("command must be a string or string array".to_owned());
        };

        #[cfg(windows)]
        {
            let mut command = Command::new("cmd");
            command.arg("/C").arg(command_text);
            return Ok(command);
        }
        #[cfg(not(windows))]
        {
            let mut command = Command::new("sh");
            command.arg("-c").arg(command_text);
            return Ok(command);
        }
    }

    if let Some(items) = command_value.as_array() {
        let mut parts = items.iter().filter_map(Value::as_str);
        let Some(program) = parts.next() else {
            return Err("command array must not be empty".to_owned());
        };
        let mut command = Command::new(program);
        command.args(parts);
        return Ok(command);
    }

    if let Some(text) = command_value.as_str() {
        let mut parts = text.split_whitespace();
        let Some(program) = parts.next() else {
            return Err("command must not be empty".to_owned());
        };
        let mut command = Command::new(program);
        command.args(parts);
        return Ok(command);
    }

    Err("command must be a string or string array".to_owned())
}
